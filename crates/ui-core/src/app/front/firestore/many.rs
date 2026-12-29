//! Adding, renaming or removing one field in several documents at once (FS-218, JOB-261), and
//! pasting into them (UX-206): what the user typed, and what becomes of each document by it, before
//! anything is sent.
//!
//! The documents are taken when the dialog is opened, each in the version that its tab showed, and
//! what is sent names just these. Whatever is typed is judged anew for each of them, under another
//! revision: a press names the revision it was drawn for, so that nothing is sent that was not
//! shown. The engine judges in the same way, and what it asks is compared with what was shown.

use std::collections::VecDeque;
use std::rc::Rc;

use firecraft_engine::commands::firestore_writes::FieldChange;
use firecraft_engine::firestore::writes::MAX_ITEMS;
use firecraft_i18n::tr;
use firecraft_model::firestore::{
    DatabaseName, DocumentPath, Edition, FieldPath, Kind, Map, Value, validate_write,
};
use firecraft_model::json::{Style, write};
use firecraft_model::typed_json::encode;

use super::pasting::Pasted;
use super::running::{Reader, Running};
use super::spot::Spot;
use super::versions::{Version, set_at, value_at};
use super::words;
use super::writing::{Everything, Held, Target, get, version_in};
use crate::app::view::ErrorReport;
use crate::app::workspace::model::TabId;
use crate::data_views::diff::{RecordDiff, diff_fields};
use crate::data_views::editors::{Draft, blank};
use crate::data_views::json::rule_text;
use crate::data_views::paste::Unparsed;
use crate::data_views::rows::path_error;
use crate::tokens::data::{COMPARED_DOCUMENTS, READ_AGAIN_AT_A_TIME};
use crate::wire;
use firecraft_engine::commands::firestore::GetOutput;

/// What is done to the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Add,
    Rename,
    Remove,
    /// Writes values that were pasted, others in each document (UX-206).
    Paste,
}

/// How the documents that something is done with were chosen. It is known when they are, and what
/// the tab shows later does not tell: a refresh leaves nothing selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Among {
    /// The user picked or pointed at each of them.
    Picked,
    /// All rows were selected at once.
    AllSelected,
    /// The same in a tree in which those of every parent are selected together: with them what is
    /// loaded below stands for everything.
    AllAcross,
    /// All that are loaded.
    Loaded,
}

impl Among {
    /// Whether they stand for everything that a result holds (SEC-061).
    #[must_use]
    pub const fn is_everything(self) -> bool {
        !matches!(self, Self::Picked)
    }
}

/// What the user asks for: the dialog about it opens.
#[derive(Clone, PartialEq, Eq)]
pub struct Wish {
    pub doing: Doing,
    pub among: Among,
    /// The path of the field, when it is known already.
    pub field: String,
    pub spots: Vec<Spot>,
    /// How many were chosen besides at which there is no document.
    pub left_out: usize,
    /// The collection of the panel that they were chosen in, as [`WriteDeed::Delete`] has it.
    ///
    /// [`WriteDeed::Delete`]: super::writing::WriteDeed::Delete
    pub of: Option<Spot>,
}

/// The name of a field is the project's (SEC-091).
impl std::fmt::Debug for Wish {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("wish"))
            .field(wire!("doing"), &self.doing)
            .field(wire!("documents"), &self.spots.len())
            .finish_non_exhaustive()
    }
}

/// That so many of what is selected are left out of a change; none when it is of all.
#[must_use]
pub fn left_out_words(count: usize) -> Option<String> {
    (count > 0).then(|| {
        tr!(
            one: "{count} selected path has no document and is left out.",
            other: "{count} selected paths have no document and are left out.",
            count = count
        )
    })
}

/// Why so many documents cannot be changed in one step, or none when they can (JOB-261).
#[must_use]
pub fn too_many(count: usize) -> Option<String> {
    (count > MAX_ITEMS).then(|| {
        tr!(
            one: "One step changes at most {most} documents, and this is {count}.",
            other: "One step changes at most {most} documents, and these are {count}.",
            count = count,
            most = MAX_ITEMS.to_string()
        )
    })
}

/// Whether the documents at `paths` are of different collections.
#[must_use]
pub fn are_apart(paths: &[String]) -> bool {
    let mut parents = paths.iter().map(|path| Some(path.rsplit_once('/')?.0));
    let first = parents.next();
    first.is_some_and(|first| parents.any(|other| other != first))
}

/// Why a document is left as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// It has the field that is to be added.
    Has,
    /// It has the field with this very value.
    Same,
    /// It has no such field.
    Lacks,
    /// It has a field of the new name.
    Taken,
    /// It holds all that is pasted into it.
    Pasted,
}

/// Why nothing is sent while a document is among those to change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    /// What is above the field is no map.
    NoMap,
    /// The change would write or replace a value that is not edited here (FS-094).
    ReadOnly,
    /// It is another version than the one that the tab shows.
    Changed,
    Gone,
    /// A map and a field inside of it would both be pasted.
    Overlaps,
}

/// Something that is typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Field,
    To,
    Value,
}

/// A change of a field that can be made.
#[derive(Clone, PartialEq)]
pub(super) enum Step {
    Add {
        field: FieldPath,
        value: Value,
        overwrite: bool,
    },
    Rename {
        field: FieldPath,
        to: FieldPath,
    },
    Remove {
        field: FieldPath,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Judged {
    Changes,
    Skipped(Skip),
    Blocked(Block),
}

/// Whether each value above `path` is a map that is edited here, or absent.
fn above(fields: &Map, path: &FieldPath) -> Result<(), Block> {
    let mut map = fields;
    let segments = path.segments();
    for name in segments.iter().take(segments.len().saturating_sub(1)) {
        match map.get(name) {
            None => return Ok(()),
            Some(value) if value.is_read_only() => return Err(Block::ReadOnly),
            Some(Value::Map(inner)) => map = inner,
            Some(_) => return Err(Block::NoMap),
        }
    }
    Ok(())
}

impl Step {
    /// What becomes of a document with the fields `before`, as the engine judges it.
    pub(super) fn judge(&self, before: &Map) -> Judged {
        let at = |path: &FieldPath| value_at(before, path);
        let skip = match self {
            Self::Add {
                field, overwrite, ..
            } => (!overwrite && at(field).is_some()).then_some(Skip::Has),
            Self::Rename { field, .. } | Self::Remove { field } if at(field).is_none() => {
                Some(Skip::Lacks)
            }
            Self::Rename { to, .. } => at(to).is_some().then_some(Skip::Taken),
            Self::Remove { .. } => None,
        };
        if let Some(skip) = skip {
            return Judged::Skipped(skip);
        }
        let paths = match self {
            Self::Add { field, .. } | Self::Remove { field } => vec![field],
            Self::Rename { field, to } => vec![field, to],
        };
        if let Some(block) = paths.into_iter().find_map(|path| above(before, path).err()) {
            return Judged::Blocked(block);
        }
        match self {
            Self::Add { field, value, .. } => match at(field) {
                Some(is) if is == value => Judged::Skipped(Skip::Same),
                Some(is) if is.holds_read_only() => Judged::Blocked(Block::ReadOnly),
                _ => Judged::Changes,
            },
            // Its value would be written again.
            Self::Rename { field, .. } if at(field).is_some_and(Value::holds_read_only) => {
                Judged::Blocked(Block::ReadOnly)
            }
            _ => Judged::Changes,
        }
    }

    /// The fields that a document with the fields `before` has after it.
    pub(super) fn after(&self, before: &Map) -> Map {
        let mut after = before.clone();
        match self {
            Self::Add { field, value, .. } => {
                set_at(&mut after, field.segments(), Some(value.clone()));
            }
            Self::Rename { field, to } => {
                let value = value_at(before, field).cloned();
                set_at(&mut after, field.segments(), None);
                set_at(&mut after, to.segments(), value);
            }
            Self::Remove { field } => set_at(&mut after, field.segments(), None),
        }
        after
    }

    /// The names that lead to the field that it is about.
    pub(super) fn written(&self) -> &[String] {
        match self {
            Self::Add { field, .. } | Self::Rename { field, .. } | Self::Remove { field } => {
                field.segments()
            }
        }
    }

    /// The same as the engine takes it.
    pub(super) fn change(&self, this: &DatabaseName) -> Option<FieldChange> {
        Some(match self {
            Self::Add {
                field,
                value,
                overwrite,
            } => FieldChange::Add {
                field: field.format(),
                value: {
                    // The text keeps what a number of JSON would lose.
                    let text = write(&encode(value, this), Style::Compact);
                    text.parse().ok()?
                },
                overwrite: *overwrite,
            },
            Self::Rename { field, to } => FieldChange::Rename {
                field: field.format(),
                to: to.format(),
            },
            Self::Remove { field } => FieldChange::Remove {
                field: field.format(),
            },
        })
    }
}

/// What is done to the documents.
#[derive(Clone)]
pub(super) enum Steps {
    /// The same in all of them.
    Every(Step),
    /// Something else in each, by its place: several fields may be written.
    Each(Rc<Vec<Vec<Step>>>),
}

impl Steps {
    /// Those of the document at the place `at`.
    pub(super) fn of(&self, at: usize) -> &[Step] {
        match self {
            Self::Every(step) => std::slice::from_ref(step),
            Self::Each(all) => all.get(at).map(Vec::as_slice).unwrap_or_default(),
        }
    }

    /// The fields that the document at the place `at` has after them, which had `before`.
    fn after(&self, at: usize, before: &Map) -> Map {
        match self.of(at) {
            [] => before.clone(),
            [first, others @ ..] => others
                .iter()
                .fold(first.after(before), |fields, step| step.after(&fields)),
        }
    }
}

/// What becomes of the documents, by their places among them.
#[derive(Default)]
pub struct Plan {
    /// Why nothing can be sent as it is typed. It is no fault of the user's while nothing is
    /// typed there.
    pub fault: Option<(Part, String)>,
    pub changed: Vec<usize>,
    pub skipped: Vec<(Skip, Vec<usize>)>,
    pub blocked: Vec<(Block, Vec<usize>)>,
    /// The cells whose text cannot be pasted there.
    pub refused: Vec<Unparsed>,
    /// How many empty texts are over fields that are not there: they write nothing.
    pub empty: usize,
    /// Whether the user has to say which type the values get where no field is yet.
    pub needs_type: bool,
    pub(super) steps: Option<Steps>,
}

/// Adds the document at `at` to those for which `why` holds.
fn note<T: PartialEq>(groups: &mut Vec<(T, Vec<usize>)>, why: T, at: usize) {
    match groups.iter_mut().find(|(it, _)| *it == why) {
        Some((_, all)) => all.push(at),
        None => groups.push((why, vec![at])),
    }
}

/// A document that may be changed.
pub(super) struct One {
    pub path: DocumentPath,
    pub version: Version,
    /// Only some of its fields were read.
    pub partial: bool,
    /// It was found to be another one than the tab shows.
    stale: Option<Block>,
}

enum Stage {
    Open,
    /// The documents of which only a part was read are read whole.
    Reading {
        left: VecDeque<usize>,
        running: Vec<(usize, Running<GetOutput>)>,
    },
    Sending,
}

/// The dialog in which a field of several documents is changed.
pub struct Many {
    pub number: u64,
    pub target: Target,
    pub doing: Doing,
    pub among: Among,
    /// They stand for everything that is loaded, and were not picked (SEC-061).
    pub(super) all: Option<Everything>,
    pub(super) tab: TabId,
    pub(super) base: Spot,
    pub this: DatabaseName,
    pub edition: Edition,
    pub(super) documents: Vec<One>,
    /// How many were chosen besides at which there is no document.
    pub without_document: usize,
    field: String,
    to: String,
    draft: Draft,
    overwrite: bool,
    pasted: Option<Pasted>,
    /// The type of what is pasted where no field is yet. Nobody chooses it but the user.
    absent: Option<Kind>,
    /// What the tab showed.
    pub(super) home: Spot,
    /// How many of the documents that are changed are shown, from the first.
    pub shown: usize,
    /// It is another one whenever [`Many::plan`] is.
    pub revision: u64,
    pub plan: Plan,
    /// Why it cannot be undone, when that is known already (FS-161).
    pub lasts: Option<String>,
    pub problem: Option<ErrorReport>,
    stage: Stage,
}

/// What a dialog is opened with.
pub(super) struct Opened {
    pub number: u64,
    pub target: Target,
    pub tab: TabId,
    pub base: Spot,
    pub lasts: Option<String>,
    pub all: Option<Everything>,
    /// What is pasted, when that is what is done.
    pub pasted: Option<Pasted>,
}

/// The path of the collection that all documents at `paths` are of, when that is below a document.
#[must_use]
pub fn below_document(paths: &[String]) -> Option<String> {
    collection_of(paths).filter(|place| place.contains('/'))
}

/// The path of the collection that all documents at `paths` are of; none when they are of several.
fn collection_of(paths: &[String]) -> Option<String> {
    let above = |path: &String| Some(path.rsplit_once('/')?.0.to_owned());
    let place = above(paths.first()?)?;
    let same = paths
        .iter()
        .all(|path| above(path).as_ref() == Some(&place));
    same.then_some(place)
}

impl Many {
    pub(super) fn new(
        opened: Opened,
        wish: &Wish,
        held: &Held,
        documents: Vec<(DocumentPath, Version, bool)>,
    ) -> Self {
        let documents = documents.into_iter().map(|(path, version, partial)| One {
            path,
            version,
            partial,
            stale: None,
        });
        let mut many = Self {
            number: opened.number,
            target: opened.target,
            doing: wish.doing,
            among: wish.among,
            all: opened.all,
            tab: opened.tab,
            base: opened.base,
            this: held.this.clone(),
            edition: held.edition,
            documents: documents.collect(),
            without_document: wish.left_out,
            field: wish.field.clone(),
            to: String::new(),
            draft: blank(Kind::String, &held.this).unwrap_or(Draft::Null),
            overwrite: false,
            pasted: opened.pasted,
            absent: None,
            home: held.home.clone(),
            shown: COMPARED_DOCUMENTS,
            revision: 0,
            plan: Plan::default(),
            lasts: opened.lasts,
            problem: None,
            stage: Stage::Open,
        };
        many.judge();
        many
    }

    // ----- what there is ------------------------------------------------------------------------

    /// Why nothing is done with everything now, when they stand for that.
    pub(super) fn why_not_all(&self) -> Option<String> {
        self.all.as_ref()?.why.clone()
    }

    #[must_use]
    pub fn field(&self) -> &str {
        &self.field
    }

    #[must_use]
    pub fn to(&self) -> &str {
        &self.to
    }

    #[must_use]
    pub const fn draft(&self) -> &Draft {
        &self.draft
    }

    #[must_use]
    pub const fn overwrites(&self) -> bool {
        self.overwrite
    }

    /// The type of what is pasted where no field is yet, once it was chosen.
    #[must_use]
    pub const fn absent(&self) -> Option<Kind> {
        self.absent
    }

    /// How many texts of a paste fall on columns that take no value.
    #[must_use]
    pub fn left_out(&self) -> usize {
        self.pasted.as_ref().map_or(0, |pasted| pasted.left_out)
    }

    /// The tab whose documents they are.
    #[must_use]
    pub const fn tab(&self) -> TabId {
        self.tab
    }

    /// How many documents there are, those that are left as they are among them.
    #[must_use]
    pub fn count(&self) -> usize {
        self.documents.len()
    }

    /// Whether they are of different collections.
    #[must_use]
    pub fn is_apart(&self) -> bool {
        let parent = |one: &One| one.path.parent();
        let mut parents = self.documents.iter().map(parent);
        let first = parents.next();
        first.is_some_and(|first| parents.any(|other| other != first))
    }

    /// The collection that all of them are of, when it is below a document.
    #[must_use]
    pub fn below(&self) -> Option<String> {
        let paths = self.documents.iter().map(|one| one.path.format());
        below_document(&paths.collect::<Vec<_>>())
    }

    /// The path of the collection that all of them are of; none when they are of several.
    #[must_use]
    pub fn collection(&self) -> Option<String> {
        let paths = self.documents.iter().map(|one| one.path.format());
        collection_of(&paths.collect::<Vec<_>>())
    }

    /// How many documents are read whole before it can be shown what becomes of them.
    #[must_use]
    pub fn to_read(&self) -> usize {
        self.documents.iter().filter(|one| one.partial).count()
    }

    #[must_use]
    pub const fn is_reading(&self) -> bool {
        matches!(self.stage, Stage::Reading { .. })
    }

    #[must_use]
    pub const fn is_sending(&self) -> bool {
        matches!(self.stage, Stage::Sending)
    }

    /// The path of the document at `at`.
    #[must_use]
    pub fn path(&self, at: usize) -> String {
        let one = self.documents.get(at);
        one.map_or_else(String::new, |one| one.path.format())
    }

    #[must_use]
    pub fn paths(&self, all: &[usize]) -> Vec<String> {
        all.iter().map(|at| self.path(*at)).collect()
    }

    /// What is changed in the document at `at`.
    #[must_use]
    pub fn diff(&self, at: usize) -> Option<RecordDiff> {
        let before = &self.documents.get(at)?.version.fields;
        let after = self.plan.steps.as_ref()?.after(at, before);
        Some(diff_fields(Some(before), Some(&after)))
    }

    /// Whether a value that is there may be replaced or removed.
    #[must_use]
    pub fn destroys(&self) -> bool {
        match (self.doing, &self.plan.steps) {
            (Doing::Add, _) => self.overwrite,
            (Doing::Paste, Some(steps)) => {
                let mut changed = self.plan.changed.iter().flat_map(|at| steps.of(*at));
                changed.any(|step| {
                    matches!(
                        step,
                        Step::Add {
                            overwrite: true,
                            ..
                        }
                    )
                })
            }
            (Doing::Paste, None) => false,
            (Doing::Rename | Doing::Remove, _) => true,
        }
    }

    /// Why nothing can be sent now.
    #[must_use]
    pub fn why_not(&self) -> Option<String> {
        if self.is_sending() {
            Some(tr!("Wait until it is answered."))
        } else if self.is_reading() {
            Some(tr!("Wait until the documents are read."))
        } else if self.to_read() > 0 {
            Some(tr!("Read the documents whole first."))
        } else if let Some((_, fault)) = &self.plan.fault {
            Some(fault.clone())
        } else if !self.plan.refused.is_empty() {
            Some(tr!(
                "Nothing is pasted while one of the values cannot be written where it falls."
            ))
        } else if !self.plan.blocked.is_empty() {
            Some(tr!(
                "Nothing is sent while one of the documents cannot be changed."
            ))
        } else if self.plan.changed.is_empty() {
            Some(tr!("No document would be changed."))
        } else {
            None
        }
    }

    // ----- what is typed ------------------------------------------------------------------------

    fn change(&mut self, change: impl FnOnce(&mut Self) -> bool) {
        // What was sent is what was typed then.
        if !self.is_sending() && change(self) {
            self.problem = None;
            self.judge();
        }
    }

    /// Takes over the path of the field as it is typed.
    pub fn set_field(&mut self, text: String) {
        self.change(|it| std::mem::replace(&mut it.field, text) != it.field);
    }

    pub fn set_to(&mut self, text: String) {
        self.change(|it| std::mem::replace(&mut it.to, text) != it.to);
    }

    pub fn set_draft(&mut self, draft: Draft) {
        self.change(|it| {
            let other = it.draft != draft;
            it.draft = draft;
            other
        });
    }

    /// Whether the value replaces one that is there.
    pub fn set_overwrite(&mut self, overwrite: bool) {
        self.change(|it| std::mem::replace(&mut it.overwrite, overwrite) != overwrite);
    }

    /// Chooses the type of what is pasted where no field is yet, once for all of it (UX-206).
    pub fn set_absent(&mut self, kind: Kind) {
        self.change(|it| it.absent.replace(kind) != Some(kind));
    }

    pub(super) fn show_more(&mut self) {
        self.shown = self.shown.saturating_add(COMPARED_DOCUMENTS);
    }

    /// The change that is typed, or what of it is no change yet.
    fn typed(&self) -> Result<Step, (Part, String)> {
        let path = |part: Part, text: &str| {
            let text = text.trim();
            if text.is_empty() {
                let missing = match part {
                    Part::To => tr!("Enter the new name of the field."),
                    _ => tr!("Enter a field."),
                };
                return Err((part, missing));
            }
            FieldPath::parse(text).map_err(|error| (part, path_error(error.rule, error.at)))
        };
        let field = path(Part::Field, &self.field)?;
        let (step, part, written) = match self.doing {
            Doing::Paste => return Err((Part::Field, tr!("Nothing was pasted."))),
            Doing::Remove => return Ok(Step::Remove { field }),
            Doing::Rename => {
                let to = path(Part::To, &self.to)?;
                let (a, b) = (field.segments(), to.segments());
                if a == b {
                    return Err((Part::To, tr!("This is the name it has.")));
                }
                if a.starts_with(b) || b.starts_with(a) {
                    return Err((
                        Part::To,
                        tr!("A field cannot be moved into itself or over what it is in."),
                    ));
                }
                let written = (to.clone(), Value::Null);
                (Step::Rename { field, to }, Part::To, written)
            }
            Doing::Add => {
                let value = self.draft.value(&self.this, self.edition);
                let value = value.map_err(|error| (Part::Value, error.message))?;
                if value.holds_read_only() {
                    return Err((
                        Part::Value,
                        tr!("FireCraft does not write a value of this kind."),
                    ));
                }
                let written = (field.clone(), value.clone());
                let overwrite = self.overwrite;
                let step = Step::Add {
                    field,
                    value,
                    overwrite,
                };
                (step, Part::Field, written)
            }
        };
        // Whether the name and the value are any that Firestore takes. What a document becomes as
        // a whole is judged before it is sent.
        let mut alone = Map::new();
        set_at(&mut alone, written.0.segments(), Some(written.1));
        if let Some(one) = self.documents.first() {
            let found = validate_write(self.edition, &self.this, &one.path, &alone);
            if let Some(violation) = found.listed().first() {
                return Err((part, rule_text(violation.rule)));
            }
        }
        Ok(step)
    }

    /// Finds out what becomes of each document.
    fn judge(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.shown = COMPARED_DOCUMENTS;
        let mut plan = Plan::default();
        for (at, one) in self.documents.iter().enumerate() {
            if let Some(stale) = one.stale {
                note(&mut plan.blocked, stale, at);
            }
        }
        if let Some(pasted) = self.pasted.clone() {
            self.judge_pasted(&pasted, &mut plan);
            self.plan = plan;
            return;
        }
        match self.typed() {
            Err(fault) => plan.fault = Some(fault),
            Ok(step) => {
                // What was not read is not taken to be missing (FS-045).
                let known = self.documents.iter().enumerate();
                let whole = self.to_read() == 0;
                for (at, one) in known.filter(|(_, one)| whole && one.stale.is_none()) {
                    match step.judge(&one.version.fields) {
                        Judged::Changes => plan.changed.push(at),
                        Judged::Skipped(why) => note(&mut plan.skipped, why, at),
                        Judged::Blocked(why) => note(&mut plan.blocked, why, at),
                    }
                }
                plan.steps = Some(Steps::Every(step));
            }
        }
        self.plan = plan;
    }

    /// The same for what is pasted.
    fn judge_pasted(&self, pasted: &Pasted, plan: &mut Plan) {
        // What was not read is not taken to be missing (FS-045).
        if self.to_read() > 0 {
            return;
        }
        let mut each = Vec::with_capacity(self.documents.len());
        for (at, one) in self.documents.iter().enumerate() {
            if one.stale.is_some() {
                each.push(Vec::new());
                continue;
            }
            let path = one.path.format();
            let of = pasted.judge((at, &path), &one.version.fields, self.absent, &self.this);
            plan.empty = plan.empty.saturating_add(of.empty);
            plan.needs_type |= of.needs_type;
            if of.overlaps {
                note(&mut plan.blocked, Block::Overlaps, at);
            } else if of.steps.is_empty() && of.refused.is_empty() {
                note(&mut plan.skipped, Skip::Pasted, at);
            } else if !of.steps.is_empty() {
                plan.changed.push(at);
            }
            plan.refused.extend(of.refused);
            each.push(of.steps);
        }
        if plan.needs_type && self.absent.is_none() {
            // What becomes of them is not known yet.
            plan.changed.clear();
            plan.skipped.clear();
            plan.fault = Some((
                Part::Value,
                tr!("Choose the type of the values for fields that are not there yet."),
            ));
        }
        plan.steps = Some(Steps::Each(Rc::new(each)));
    }

    // ----- reading and sending ------------------------------------------------------------------

    /// Reads the documents whole of which the tab holds only a part (FS-218).
    pub(super) fn read_whole(&mut self, engine: &Reader) {
        if !matches!(self.stage, Stage::Open) || self.to_read() == 0 {
            return;
        }
        let partial = self.documents.iter().enumerate();
        let partial = partial.filter(|(_, one)| one.partial);
        self.problem = None;
        self.stage = Stage::Reading {
            left: partial.map(|(at, _)| at).collect(),
            running: Vec::new(),
        };
        self.read_on(engine);
    }

    fn read_on(&mut self, engine: &Reader) {
        let Stage::Reading { left, running } = &mut self.stage else {
            return;
        };
        while running.len() < READ_AGAIN_AT_A_TIME
            && let Some(at) = left.pop_front()
        {
            if let Some(one) = self.documents.get(at) {
                running.push((at, get(engine, &self.base.at(one.path.format()))));
            }
        }
        if running.is_empty() {
            self.stage = Stage::Open;
        }
    }

    /// Reads no more, for `problem`.
    pub(super) fn stop_reading(&mut self, problem: ErrorReport) {
        self.stage = Stage::Open;
        self.problem = Some(problem);
    }

    /// Takes in the documents that were read whole. Whether one was.
    pub(super) fn follow(&mut self, engine: &Reader) -> bool {
        let Stage::Reading { left, running } = &mut self.stage else {
            return false;
        };
        let mut read = Vec::new();
        running.retain_mut(|(at, running)| {
            let Some(result) = running.ended() else {
                return true;
            };
            read.push((*at, result));
            false
        });
        if read.is_empty() {
            return false;
        }
        for (at, result) in read {
            let Some(one) = self.documents.get_mut(at) else {
                continue;
            };
            match result.map(|output| version_in(&output, &self.this)) {
                Ok(Ok(now)) => {
                    one.partial = false;
                    match now {
                        // It is compared with the version that the tab shows, and no newer one is
                        // taken in its place.
                        Some(now) if now.updated == one.version.updated => one.version = now,
                        Some(_) => one.stale = Some(Block::Changed),
                        None => one.stale = Some(Block::Gone),
                    }
                }
                Ok(Err(())) => {
                    left.clear();
                    self.problem = Some(crate::app::view::said(tr!(
                        "A document arrived in a form this version cannot read."
                    )));
                }
                Err(error) => {
                    left.clear();
                    let what = tr!("The documents could not be read.");
                    self.problem = Some(words::refusal(&error, &what, words::Sought::Documents));
                }
            }
        }
        self.read_on(engine);
        self.judge();
        true
    }

    /// What is sent, once: the documents and the change as they are shown under `revision`.
    pub(super) fn send(&mut self, revision: u64) -> Option<(Vec<String>, Steps)> {
        if revision != self.revision || self.why_not().is_some() {
            return None;
        }
        let steps = self.plan.steps.clone()?;
        self.stage = Stage::Sending;
        self.problem = None;
        Some((self.paths(&self.plan.changed), steps))
    }

    /// It was not sent, or not made: what is typed can be changed again.
    pub(super) fn not_made(&mut self, problem: Option<ErrorReport>) {
        self.stage = Stage::Open;
        self.problem = problem;
    }

    /// The documents that are changed, as they are after it.
    pub(super) fn after(&self, steps: &Steps) -> Rc<Vec<After>> {
        let changed = self.plan.changed.iter();
        let after = changed.filter_map(|at| {
            let one = self.documents.get(*at)?;
            Some(After {
                path: one.path.format(),
                on: one.version.clone(),
                fields: steps.after(*at, &one.version.fields),
            })
        });
        Rc::new(after.collect())
    }
}

/// A document as a change of several leaves it.
pub(super) struct After {
    pub path: String,
    /// The version that it is changed on.
    pub on: Version,
    pub fields: Map,
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::below_document;

    #[test]
    fn documents_are_said_to_be_of_one_collection_when_all_of_them_are() {
        covers!("SEC-052");
        let of = |paths: &[&str]| {
            let paths: Vec<String> = paths.iter().map(|&path| path.to_owned()).collect();
            below_document(&paths)
        };
        assert_eq!(of(&["c/a/d/1", "c/a/d/2"]).as_deref(), Some("c/a/d"));
        assert_eq!(of(&["c/a/d/1", "c/a/d/2", "c/b/d/1"]), None);
        assert_eq!(of(&["c/a", "c/b"]), None, "it is not below a document");
        assert_eq!(of(&[]), None);
    }
}
