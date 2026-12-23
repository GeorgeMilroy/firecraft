//! The query that is being written in the tab of a collection (spec 007, section 5): apart from
//! the one whose results are shown, checked as it is written, and sent by **Run** alone. It is
//! written in parts or as JSON, and each shows what was changed in the other (FS-050).

pub mod asked;
pub mod check;
pub mod fields;
pub mod form;
pub mod index;
pub mod local;
pub mod text;
pub mod totals;
pub mod words;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use firecraft_engine::commands::firestore_queries::AnswersParams;
use firecraft_i18n::tr;
use firecraft_model::firestore::query::{
    Answers, Cursor, Operand, Query, query_violations, write_query,
};
use firecraft_model::firestore::{DatabaseName, Edition, rest};
use firecraft_model::json::{self, Style};

use self::check::{
    At, Checked, Problem, Severity, asks_where, check, elsewhere, rule_words, without_unused,
};
use self::form::Form;
use self::text::{Unread, read_text};
use crate::app::front::firestore::spot::Spot;
use crate::data_views::json::inert_json;
use crate::data_views::settings::DisplaySettings;
use crate::data_views::value::{ShowContext, display_text, inert};
use crate::wire;

/// How the query is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Parts,
    Json,
}

/// The last check, and what it was of.
type Kept = Option<(u64, Edition, Rc<Checked>)>;

/// See the module documentation.
#[derive(Clone)]
pub struct Builder {
    spot: Spot,
    this: DatabaseName,
    /// The builder is unfolded.
    pub open: bool,
    mode: Mode,
    form: Form,
    text: String,
    /// Counts the changes, those of [`Builder::replaced`] among them.
    revision: u64,
    /// Counts the times that the query came from elsewhere than the user's typing.
    replaced: u64,
    /// Why the last text that was pasted is not here.
    refused: Vec<Unread>,
    checked: RefCell<Kept>,
    /// Its conditions are for the loaded documents, to which the limits of queries do not apply.
    local: bool,
}

/// Counts only: a query is the project's data (SEC-091).
impl std::fmt::Debug for Builder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("builder"))
            .field(wire!("open"), &self.open)
            .field(wire!("mode"), &self.mode)
            .field(wire!("form"), &self.form)
            .field(wire!("text"), &self.text.len())
            .finish_non_exhaustive()
    }
}

impl Builder {
    pub(super) fn new(spot: Spot, this: DatabaseName) -> Self {
        Self {
            spot,
            this,
            open: false,
            mode: Mode::Parts,
            form: Form::default(),
            text: String::new(),
            revision: 0,
            replaced: 0,
            refused: Vec::new(),
            checked: RefCell::new(None),
            local: false,
        }
    }

    fn local(spot: Spot, this: DatabaseName) -> Self {
        Self {
            local: true,
            ..Self::new(spot, this)
        }
    }

    pub(super) const fn spot(&self) -> &Spot {
        &self.spot
    }

    /// One for the same collection, with nothing written.
    pub(super) fn emptied(&self) -> Self {
        Self::new(self.spot.clone(), self.this.clone())
    }

    /// What is written, for the collection at `spot` of the database `this`: a reference to a
    /// document of the old database names the one of the new. Cursors are places among the old
    /// documents, and are dropped (UX-309).
    pub(super) fn moved(mut self, spot: &Spot, this: &DatabaseName) -> Self {
        let text = match self.mode {
            Mode::Parts => None,
            Mode::Json => read_text(&self.text, &self.this).ok(),
        };
        // The parts write references relative to their database, and JSON in full.
        let parts = text.filter(|query| {
            query.database.is_none() && elsewhere(query, &self.spot).is_none() && !asks_where(query)
        });
        if let Some(query) = parts {
            let mut form = Self::new(spot.clone(), this.clone());
            form.form = Form::of(&query, &self.this, 0);
            form.form.start_at = None;
            form.form.end_at = None;
            if let Some(query) = &form.checked(Edition::Enterprise).query {
                self.text = inert_json(&write_query(query, Style::Indented));
            }
        }
        self.form.start_at = None;
        self.form.end_at = None;
        self.spot = spot.clone();
        self.this = this.clone();
        self.replaced = self.replaced.wrapping_add(1);
        self.checked = RefCell::default();
        self.changed();
        self
    }

    #[must_use]
    pub const fn form(&self) -> &Form {
        &self.form
    }

    #[must_use]
    pub const fn mode(&self) -> Mode {
        self.mode
    }

    /// The JSON as it is typed.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Changes when the whole query was put here, so that a view takes it over anew.
    #[must_use]
    pub const fn replaced(&self) -> u64 {
        self.replaced
    }

    /// The database that references are written relative to.
    #[must_use]
    pub const fn this(&self) -> &DatabaseName {
        &self.this
    }

    /// Why the last text that was pasted did not become the query.
    #[must_use]
    pub fn refused(&self) -> &[Unread] {
        &self.refused
    }

    pub fn dismiss_refused(&mut self) {
        self.refused.clear();
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.refused.clear();
    }

    /// Changes the parts. Sends nothing.
    pub fn change<T>(&mut self, how: impl FnOnce(&mut Form) -> T) -> T {
        self.changed();
        how(&mut self.form)
    }

    pub fn set_text(&mut self, text: &str) {
        if self.text != text {
            text.clone_into(&mut self.text);
            self.changed();
        }
    }

    /// Whether nothing is written.
    #[must_use]
    pub fn is_blank(&self) -> bool {
        match self.mode {
            Mode::Parts => self.form.is_plain(),
            Mode::Json => false,
        }
    }

    /// Asks for the whole collection again.
    pub fn clear(&mut self) {
        self.form = Form::after(self.form.last());
        self.text.clear();
        self.mode = Mode::Parts;
        self.replaced = self.replaced.wrapping_add(1);
        self.changed();
    }

    /// Puts `query` here in place of what is written: as JSON when it reads another place than
    /// the parts can name.
    pub fn put(&mut self, query: &Query) {
        if elsewhere(query, &self.spot).is_some() || asks_where(query) {
            self.mode = Mode::Json;
            self.text = inert_json(&write_query(query, Style::Indented));
        } else {
            if self.mode == Mode::Json {
                self.text = inert_json(&write_query(query, Style::Indented));
            }
            self.form = Form::of(query, &self.this, self.form.last());
        }
        self.replaced = self.replaced.wrapping_add(1);
        self.changed();
    }

    /// Puts the query that `text` writes here (FS-210). One that cannot be read changes
    /// nothing, and [`Builder::refused`] says why.
    pub fn paste(&mut self, text: &str) {
        self.open = true;
        match read_text(text, &self.this) {
            Ok(query) => self.put(&query),
            Err(unread) => self.refused = unread,
        }
    }

    /// Shows the query as `mode`, unless [`Builder::held_in`] says why not.
    pub fn set_mode(&mut self, mode: Mode, edition: Edition) {
        if mode == self.mode || self.held_in(edition).is_some() {
            return;
        }
        let Some(query) = self.checked(edition).query.clone() else {
            return;
        };
        self.mode = mode;
        self.put(&query);
    }

    /// Why the query cannot be shown in the other mode now.
    #[must_use]
    pub fn held_in(&self, edition: Edition) -> Option<String> {
        let checked = self.checked(edition);
        if checked.query.is_none() {
            return Some(match self.mode {
                Mode::Parts => tr!("Finish the parts that are marked first."),
                Mode::Json => tr!("Mend the JSON first."),
            });
        }
        if self.mode == Mode::Json && checked.query.as_ref().is_some_and(asks_where) {
            return Some(tr!(
                "The query asks for a document of its path when it runs. Only JSON writes that."
            ));
        }
        (self.mode == Mode::Json && checked.elsewhere.is_some())
            .then(|| tr!("The query reads another place than this tab. Open it there first."))
    }

    /// Why `query` cannot be sent to a database of `edition` from here.
    pub(super) fn refuses(&self, query: &Query, edition: Edition) -> Option<String> {
        let mut other = Self::new(self.spot.clone(), self.this.clone());
        other.put(query);
        let checked = other.checked(edition);
        checked.refusal().map(|problem| problem.message.clone())
    }

    /// What is written, checked for a database of `edition`.
    #[must_use]
    pub fn checked(&self, edition: Edition) -> Rc<Checked> {
        let mut kept = self.checked.borrow_mut();
        if let Some((revision, of, checked)) = &*kept
            && (*revision, *of) == (self.revision, edition)
        {
            return checked.clone();
        }
        let checked = Rc::new(match self.mode {
            Mode::Parts => check(&self.form, &self.spot, &self.this, edition, self.local),
            Mode::Json => self.check_text(edition),
        });
        *kept = Some((self.revision, edition, checked.clone()));
        checked
    }

    fn check_text(&self, edition: Edition) -> Checked {
        let query = match read_text(&self.text, &self.this) {
            Ok(query) => without_unused(query),
            Err(unread) => {
                let problems = unread.into_iter().map(|unread| Problem {
                    at: At::Text(unread.at.map(|at| at.offset)),
                    severity: Severity::Wrong,
                    message: unread.said(),
                });
                return Checked {
                    problems: problems.collect(),
                    ..Checked::default()
                };
            }
        };
        let mut problems = Vec::new();
        let mut add = |severity, message| {
            problems.push(Problem {
                at: At::Whole,
                severity,
                message,
            });
        };
        for violation in query_violations(&query) {
            let words = rule_words(&violation);
            let words = match violation.condition {
                Some(number) => tr!(
                    "Condition {number}: {message}",
                    number = number.to_string(),
                    message = words
                ),
                None => words,
            };
            let warns = edition == Edition::Enterprise && violation.rule.is_edition_limit();
            let severity = if warns {
                Severity::Warning
            } else {
                Severity::Wrong
            };
            add(severity, words);
        }
        let elsewhere = elsewhere(&query, &self.spot);
        if let Some(there) = &elsewhere {
            let message = tr!(
                "This query reads {path} in the database {database}, not what this tab shows.",
                path = inert(there.path().unwrap_or_default()).0,
                database = inert(&there.database).0
            );
            add(Severity::Wrong, message);
        }

        Checked {
            query: Some(query),
            problems,
            elsewhere,
        }
    }

    /// The query as FireCraft writes it to the clipboard (UX-343).
    #[must_use]
    pub fn copied(&self, edition: Edition) -> Option<String> {
        let checked = self.checked(edition);
        let query = checked.query.as_ref()?;
        Some(inert_json(&write_query(query, Style::Indented)))
    }
}

/// `answers` as the engine takes them.
pub(super) fn given(answers: &Answers) -> AnswersParams {
    let values: BTreeMap<_, _> = answers
        .values
        .iter()
        .map(|(name, value)| {
            let written = json::write(&rest::write_value(value), Style::Compact);
            (name.clone(), written.into())
        })
        .collect();
    AnswersParams {
        values,
        wildcards: answers.wildcards.clone(),
    }
}

/// Where `cursor` lets the documents start or, for the `end`, stop, in words (FS-207).
#[must_use]
pub fn cursor_words(cursor: &Cursor, end: bool, this: &DatabaseName) -> String {
    let settings = DisplaySettings::default();
    let context = ShowContext {
        settings: &settings,
        this,
        system: None,
    };
    let values = cursor.values.iter().map(|operand| match operand {
        Operand::Value(value) => display_text(Some(value), &context),
        Operand::Parameter(name) => format!("${}", inert(name).0),
    });
    let values = values.collect::<Vec<_>>().join(", ");
    match (end, cursor.before) {
        (false, true) => tr!("Starts at {values}", values = values),
        (false, false) => tr!("Starts after {values}", values = values),
        (true, true) => tr!("Ends before {values}", values = values),
        (true, false) => tr!("Ends at {values}", values = values),
    }
}

/// What `query` asks beyond the whole collection, in a few words; none when it asks nothing.
#[must_use]
pub fn in_short(query: &Query) -> Option<String> {
    let mut parts = Vec::new();
    if query.target.all_descendants {
        let id = inert(&query.target.collection_id).0;
        parts.push(tr!("all collections named {id}", id = id));
    }
    let conditions = query.conditions().len();
    if conditions > 0 {
        parts.push(tr!(
            one: "{count} condition",
            other: "{count} conditions",
            count = u64::try_from(conditions).unwrap_or(u64::MAX)
        ));
    }
    if !query.orders.is_empty() {
        let fields = query.orders.iter();
        let fields: Vec<String> = fields.map(|it| inert(&it.field.format()).0).collect();
        parts.push(tr!("ordered by {fields}", fields = fields.join(", ")));
    }
    if let Some(fields) = query.projected_fields() {
        parts.push(tr!(
            one: "{count} field",
            other: "{count} fields",
            count = u64::try_from(fields.len()).unwrap_or(u64::MAX)
        ));
    }
    if let Some(limit) = query.limit {
        parts.push(tr!("at most {limit}", limit = limit.to_string()));
    }
    if let Some(offset) = query.offset.filter(|offset| *offset > 0) {
        parts.push(tr!("after skipping {offset}", offset = offset.to_string()));
    }
    if query.start_at.is_some() || query.end_at.is_some() {
        parts.push(tr!("with a start or an end"));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}
