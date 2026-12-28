//! The fields of a document while they are typed: one draft for each value, or the whole as Typed
//! JSON (UX-112, UX-113, FS-081 to FS-086). What is typed is judged at once, and says where it
//! cannot be saved and how much of it differs from what was read. A large text is judged when the
//! user pauses, or when something depends on what it is: [`Drafts::verdict`] is always of the text
//! as it is now.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_model::firestore::{
    DatabaseName, DocumentPath, Edition, Map, Place, document_size, validate_write,
};

use crate::data_views::diff::{DiffPath, Step};
use crate::data_views::editor_ops::{Changing, Op, apply, draft_at};
use crate::data_views::editors::{
    Draft, Edited, Entry, SizeReport, entries, map_value, size_report,
};
use crate::data_views::json::{EditContext, check, fields_text, rule_text};
use crate::data_views::list::touch;
use crate::data_views::value::inert;
use crate::tokens::data::CHECKED_BYTES;
use crate::wire;

/// How the fields are typed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Form {
    /// An editor for each value.
    #[default]
    Fields,
    /// The whole as Typed JSON.
    Json,
}

/// What keeps the fields from being saved.
#[derive(Clone, PartialEq, Eq)]
pub struct Fault {
    /// Where and why, in words.
    pub said: String,
    /// The value it is about.
    pub at: Option<DiffPath>,
    /// The place in the text, in bytes.
    pub offset: Option<usize>,
}

/// What was typed, judged.
#[derive(Clone, Default)]
pub struct Verdict {
    /// Whether it differs from what was read, or cannot be read back.
    pub changed: bool,
    pub fault: Option<Fault>,
    /// The fields, when they can be saved.
    pub fields: Option<Map>,
    /// How they differ from what was read, when they do and can be saved.
    pub edited: Option<Edited>,
    pub size: Option<SizeReport>,
}

/// The drafts are held once, by the state and by the view that edits them.
pub type Shared = Rc<RefCell<Drafts>>;

/// See the module documentation.
pub struct Drafts {
    this: DatabaseName,
    edition: Edition,
    path: DocumentPath,
    /// The fields as they were read.
    base: Map,
    base_entries: Vec<Entry>,
    entries: Vec<Entry>,
    form: Form,
    text: String,
    /// The text of the fields as they were read, while the text is what is typed.
    base_text: String,
    changing: Option<Changing>,
    /// Counts the changes that were not typed, after which a view builds its controls anew.
    shape: u64,
    verdict: RefCell<Rc<Verdict>>,
    /// The verdict is of an earlier text.
    stale: Cell<bool>,
    /// Counts the changes of what is typed, each of which was judged.
    changes: Cell<u64>,
}

/// Counts only: all of it is the project's data (SEC-091).
impl std::fmt::Debug for Drafts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("drafts"))
            .field(wire!("form"), &self.form)
            .field(wire!("fields"), &self.entries.len())
            .field(wire!("changed"), &self.is_changed())
            .finish_non_exhaustive()
    }
}

impl Drafts {
    /// The drafts of `base`, the fields of the document at `path`.
    #[must_use]
    pub fn of(base: Map, path: DocumentPath, this: DatabaseName, edition: Edition) -> Self {
        let held = entries(&base, &this);
        let drafts = Self {
            this,
            edition,
            path,
            base,
            base_entries: held.clone(),
            entries: held,
            form: Form::Fields,
            text: String::new(),
            base_text: String::new(),
            changing: None,
            shape: 0,
            verdict: RefCell::default(),
            stale: Cell::new(false),
            changes: Cell::new(0),
        };
        drafts.judge();
        drafts
    }

    /// What saving `fields` over `base` would send, as if they had been typed.
    pub(super) fn verdict_of(
        base: Map,
        fields: &Map,
        path: DocumentPath,
        this: DatabaseName,
        edition: Edition,
    ) -> Rc<Verdict> {
        let mut drafts = Self::of(base, path, this, edition);
        drafts.take(fields);
        drafts.verdict()
    }

    /// Holds `fields`, as if they had been typed.
    pub(super) fn take(&mut self, fields: &Map) {
        self.entries = entries(fields, &self.this);
        self.reshaped();
    }

    #[must_use]
    pub const fn this(&self) -> &DatabaseName {
        &self.this
    }

    #[must_use]
    pub const fn edition(&self) -> Edition {
        self.edition
    }

    #[must_use]
    pub const fn form(&self) -> Form {
        self.form
    }

    /// The fields as they were read.
    #[must_use]
    pub const fn base(&self) -> &Map {
        &self.base
    }

    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The text, while the whole is typed as JSON.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    #[must_use]
    pub const fn shape(&self) -> u64 {
        self.shape
    }

    /// Which change of what is typed was judged last. What was found out about the values holds as
    /// long as this and [`Self::shape`] stay.
    #[must_use]
    pub const fn changes(&self) -> u64 {
        self.changes.get()
    }

    /// The change of type that is looked at.
    #[must_use]
    pub const fn changing(&self) -> Option<&Changing> {
        self.changing.as_ref()
    }

    /// What is typed now, judged. Whatever is decided by it asks for this one.
    #[must_use]
    pub fn verdict(&self) -> Rc<Verdict> {
        if self.stale.get() {
            self.judge();
        }
        self.seen()
    }

    /// The last verdict, which may be of an earlier text while [`Self::is_stale`]: to be drawn,
    /// and never to decide by.
    #[must_use]
    pub fn seen(&self) -> Rc<Verdict> {
        Rc::clone(&self.verdict.borrow())
    }

    /// Whether the text was typed since it was judged.
    #[must_use]
    pub const fn is_stale(&self) -> bool {
        self.stale.get()
    }

    /// Whether something typed would be lost, without judging it: until a large text is judged,
    /// any other text than the one that was read counts.
    #[must_use]
    pub fn is_changed(&self) -> bool {
        if self.stale.get() {
            self.text != self.base_text
        } else {
            self.verdict.borrow().changed
        }
    }

    fn reshaped(&mut self) {
        self.shape = self.shape.wrapping_add(1);
        self.judge();
    }

    /// Adds, removes, moves or replaces a value.
    pub fn change(&mut self, op: Op) {
        let looks = matches!(op, Op::Changing(_));
        apply(&mut self.entries, op, &mut self.changing, &self.this);
        self.shape = self.shape.wrapping_add(1);
        if !looks {
            self.judge();
        }
    }

    /// The value of the field that the names `path` lead to, and where it is.
    #[must_use]
    pub fn at(&self, path: &[String]) -> Option<(Vec<usize>, Draft)> {
        let mut entries = &self.entries;
        let mut at = Vec::new();
        let (last, before) = path.split_last()?;
        for name in before {
            let place = entries.iter().position(|entry| entry.name == *name)?;
            at.push(place);
            match &entries.get(place)?.draft {
                Draft::Map(held) => entries = held,
                _ => return None,
            }
        }
        let place = entries.iter().position(|entry| entry.name == *last)?;
        at.push(place);
        Some((at, entries.get(place)?.draft.clone()))
    }

    /// Takes over the value typed at the index path `at`.
    pub fn set_draft(&mut self, at: &[usize], draft: Draft) {
        if let Some(held) = draft_at(&mut self.entries, at)
            && *held != draft
        {
            *held = draft;
            // The conversion that was looked at is of another value.
            if self.changing.take().is_some() {
                self.shape = self.shape.wrapping_add(1);
            }
            self.judge();
        }
    }

    /// Takes over the name typed for the field at the index path `at`.
    pub fn set_name(&mut self, at: &[usize], name: String) {
        let Some((last, parent)) = at.split_last() else {
            return;
        };
        let siblings = if parent.is_empty() {
            Some(&mut self.entries)
        } else {
            match draft_at(&mut self.entries, parent) {
                Some(Draft::Map(children)) => Some(children),
                _ => None,
            }
        };
        if let Some(entry) = siblings.and_then(|siblings| siblings.get_mut(*last))
            && entry.name != name
        {
            entry.name = name;
            self.judge();
        }
    }

    /// Takes over the text as it is typed. A large one is not judged with every key.
    pub fn set_text(&mut self, text: String) {
        if self.text != text {
            self.text = text;
            if self.text.len() > CHECKED_BYTES {
                self.stale.set(true);
            } else {
                self.judge();
            }
        }
    }

    /// Goes over to the other form with what is typed.
    ///
    /// # Errors
    ///
    /// What is typed cannot be read back, so that it would be lost: it stays as it is.
    pub fn switch(&mut self, form: Form) -> Result<(), String> {
        if form == self.form {
            return Ok(());
        }
        let verdict = self.verdict();
        let Some(fields) = verdict.fields.clone() else {
            let said = verdict.fault.as_ref();
            return Err(said.map(|fault| fault.said.clone()).unwrap_or_default());
        };
        match form {
            Form::Json => {
                self.text = fields_text(&fields, &self.this);
                self.base_text = fields_text(&self.base, &self.this);
            }
            Form::Fields => {
                self.entries = entries(&fields, &self.this);
                self.text.clear();
                self.base_text.clear();
            }
        }
        self.changing = None;
        self.form = form;
        self.reshaped();
        Ok(())
    }

    /// Shows `text`, which is written of the fields of a file, in place of what is typed (FS-221).
    /// It is typed as Typed JSON, where a value that `FireCraft` does not edit is compared with the
    /// one that was read (FS-094).
    pub(super) fn load(&mut self, text: String) {
        self.text = text;
        self.base_text = fields_text(&self.base, &self.this);
        self.changing = None;
        self.form = Form::Json;
        self.reshaped();
    }

    /// The fields of the map at `parent`, or of the document, that have the name of another one of
    /// the same map (FS-084). The items of an array have no name.
    #[must_use]
    pub fn namesakes(&self, parent: &[usize]) -> HashSet<usize> {
        let mut siblings = self.entries.as_slice();
        let mut held: Option<&Draft> = None;
        for index in parent {
            held = match held {
                None => siblings.get(*index).map(|entry| &entry.draft),
                Some(Draft::Map(children)) => children.get(*index).map(|entry| &entry.draft),
                Some(Draft::Array(items)) => items.get(*index),
                Some(_) => None,
            };
            siblings = match held {
                Some(Draft::Map(children)) => children,
                Some(_) => &[],
                None => return HashSet::new(),
            };
        }
        touch(siblings.len());
        let mut first = HashMap::with_capacity(siblings.len());
        let mut found = HashSet::new();
        for (at, entry) in siblings.iter().enumerate() {
            if let Some(other) = first.insert(entry.name.as_str(), at) {
                found.extend([other, at]);
            }
        }
        found
    }

    fn judge(&self) {
        let mut verdict = match self.form {
            Form::Fields => self.judge_entries(),
            Form::Json => self.judge_text(),
        };
        verdict.edited = verdict
            .fields
            .clone()
            .filter(|_| verdict.fault.is_none())
            .and_then(|fields| Edited::of(&self.base, fields));
        // The names and the order of a map say nothing: what counts is what would be saved.
        if verdict.fault.is_none() {
            verdict.changed = verdict.edited.is_some();
        }
        self.verdict.replace(Rc::new(verdict));
        self.changes.set(self.changes.get().wrapping_add(1));
        self.stale.set(false);
    }

    fn judge_entries(&self) -> Verdict {
        let changed = self.entries != self.base_entries;
        let fields = match map_value(
            &self.entries,
            &self.this,
            self.edition,
            &DiffPath::default(),
        ) {
            Ok(fields) => fields,
            Err(error) => {
                let named = match error.path.0.last() {
                    Some(Step::Field(name)) if name.is_empty() => tr!("A field without a name"),
                    _ => inert(&error.path.text()).0,
                };
                return Verdict {
                    changed,
                    fault: Some(Fault {
                        said: tr!("{field}: {message}", field = named, message = error.message),
                        at: Some(error.path),
                        offset: None,
                    }),
                    ..Verdict::default()
                };
            }
        };
        let found = validate_write(self.edition, &self.this, &self.path, &fields);
        let fault = found.listed().first().map(|violation| {
            let message = rule_text(violation.rule);
            match &violation.place {
                Place::Document => Fault {
                    said: message,
                    at: None,
                    offset: None,
                },
                Place::Field(path) => Fault {
                    said: tr!(
                        "{field}: {message}",
                        field = inert(&path.format()).0,
                        message = message
                    ),
                    at: Some(DiffPath(
                        path.segments().iter().cloned().map(Step::Field).collect(),
                    )),
                    offset: None,
                },
            }
        });
        Verdict {
            // A document that already breaks a rule is not a change of the user's.
            changed,
            size: Some(size_report(
                document_size(&self.path, &fields),
                self.edition,
            )),
            fault,
            fields: Some(fields),
            edited: None,
        }
    }

    fn judge_text(&self) -> Verdict {
        let checked = check(
            &self.text,
            &EditContext {
                edition: self.edition,
                this: &self.this,
                path: &self.path,
                opened: &self.base,
            },
        );
        let fault = checked.problems.first().map(|problem| Fault {
            said: problem.said(),
            at: None,
            offset: problem.at.map(|at| at.offset),
        });
        Verdict {
            changed: self.text != self.base_text,
            size: checked.size.map(|size| size_report(size, self.edition)),
            fault,
            fields: checked.fields,
            edited: None,
        }
    }
}
