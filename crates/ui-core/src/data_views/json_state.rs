//! What the JSON view shows and keeps (UX-111, FS-027): the text as Typed JSON or plain JSON,
//! its folds, the matches of Find and the current line. Nothing here draws.

use std::collections::BTreeSet;
use std::ops::Range;

use firecraft_model::firestore::{DatabaseName, Map, Value};

use super::find::FindState;
use super::json::{Markers, Outline, fields_text, plain_fields_text, plain_value_text, value_text};
use super::settings::DisplaySettings;
use crate::dates::SystemTime;
use crate::tokens::data::LARGE_VALUE_BYTES;

/// Which JSON the view shows (FS-027).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum JsonForm {
    /// Typed JSON, which keeps every type (JOB-040).
    #[default]
    Typed,
    /// Plain JSON, which does not (JOB-044): offered under a label that says so.
    Plain,
}

/// What the view shows.
#[derive(Clone, Copy, Debug)]
pub enum JsonSource<'a> {
    /// A document's fields.
    Fields(&'a Map),
    /// One value.
    Value(&'a Value),
}

/// Whether the banner offers editing as Typed JSON (UX-111, FS-086).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditOffer {
    /// The service does not allow it: the banner says the view is read-only.
    NotOffered,
    /// The banner offers **Edit as Typed JSON**.
    Offered,
    /// Offered but not now, for this reason (UX-083).
    Disabled(String),
}

/// What the caller hands in each frame.
#[derive(Clone)]
pub struct JsonViewInput<'a> {
    /// The name of what is shown (for example, the document's ID).
    pub label: &'a str,
    pub source: JsonSource<'a>,
    /// Changes whenever the source changes: the text is written again only then.
    pub revision: u64,
    pub edit: EditOffer,
    pub settings: &'a DisplaySettings,
    pub this: &'a DatabaseName,
    pub system: Option<&'a SystemTime>,
}

/// The label names what is shown (SEC-091).
impl std::fmt::Debug for JsonViewInput<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("json_view_input"))
            .field(crate::wire!("label"), &self.label.len())
            .field(crate::wire!("source"), &self.source)
            .field(crate::wire!("revision"), &self.revision)
            .finish_non_exhaustive()
    }
}

/// What the user asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsonViewAction {
    /// Edit the document as Typed JSON (FS-086): the caller opens the editor.
    Edit,
}

/// The text as written, its lines and folds, and whether it is above 1 MiB.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Prepared {
    pub key: Option<(u64, JsonForm)>,
    pub text: String,
    pub outline: Outline,
    pub large: bool,
    /// The most characters any line has: the width of the view.
    pub widest: usize,
}

/// One match of Find: its line, and its byte range in the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub line: usize,
    pub range: Range<usize>,
}

/// What the caller keeps while the view is open.
#[derive(Clone, Default)]
pub struct JsonViewState {
    /// Typed or plain JSON; the user's choice.
    pub form: JsonForm,
    /// The find bar (UX-108).
    pub find: FindState,
    pub folded: BTreeSet<usize>,
    pub prepared: Prepared,
    pub markers: Option<Markers>,
    /// The lines shown, folds left out.
    pub visible: Vec<usize>,
    pub matches: Vec<Match>,
    /// The query and case the matches were found for.
    pub found_for: (String, bool),
    /// The current line, a line of the text.
    pub cursor: usize,
    /// Scroll to the current line in the next frame.
    pub reveal: bool,
}

/// The text and what is searched for are the project's data (SEC-091): sizes only.
impl std::fmt::Debug for JsonViewState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("json_view_state"))
            .field(crate::wire!("form"), &self.form)
            .field(crate::wire!("find"), &self.find)
            .field(crate::wire!("prepared"), &self.prepared)
            .field(crate::wire!("folded"), &self.folded.len())
            .field(crate::wire!("matches"), &self.matches.len())
            .field(crate::wire!("cursor"), &self.cursor)
            .finish_non_exhaustive()
    }
}

impl JsonViewState {
    /// The text the view shows, as written (FS-027): what copy copies.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.prepared.text
    }

    /// How many lines the text has.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.prepared.outline.len()
    }

    /// Whether the text is above 1 MiB, shown without coloring and folding.
    #[must_use]
    pub fn is_large(&self) -> bool {
        self.prepared.large
    }

    /// The lines shown, folds left out.
    #[must_use]
    pub fn visible_lines(&self) -> usize {
        self.visible.len()
    }

    /// The current line, from 0.
    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    /// Moves the current line to `line` and scrolls it into view, unfolding what hides it.
    pub fn go_to_line(&mut self, line: usize) {
        self.cursor = line.min(self.line_count().saturating_sub(1));
        self.unfold_around(self.cursor);
        self.reveal = true;
    }

    /// Folds every region that folds (UX-111).
    pub fn fold_all(&mut self) {
        if self.prepared.large {
            return;
        }
        self.folded = self
            .prepared
            .outline
            .folds
            .iter()
            .enumerate()
            .filter_map(|(line, end)| end.map(|_| line))
            .collect();
        self.refresh_visible();
        self.cursor = self.visible.first().copied().unwrap_or(0);
    }

    /// Unfolds everything.
    pub fn unfold_all(&mut self) {
        self.folded.clear();
        self.refresh_visible();
    }

    /// Folds or unfolds the region `line` opens.
    pub fn toggle_fold(&mut self, line: usize) {
        if self
            .prepared
            .outline
            .folds
            .get(line)
            .copied()
            .flatten()
            .is_none()
        {
            return;
        }
        if !self.folded.remove(&line) {
            self.folded.insert(line);
        }
        self.refresh_visible();
    }

    pub fn prepare(&mut self, input: &JsonViewInput<'_>) {
        let key = Some((input.revision, self.form));
        if self.prepared.key == key {
            return;
        }
        let text = match (input.source, self.form) {
            (JsonSource::Fields(fields), JsonForm::Typed) => fields_text(fields, input.this),
            (JsonSource::Fields(fields), JsonForm::Plain) => plain_fields_text(fields, input.this),
            (JsonSource::Value(value), JsonForm::Typed) => value_text(value, input.this),
            (JsonSource::Value(value), JsonForm::Plain) => plain_value_text(value, input.this),
        };
        let large = text.len() > LARGE_VALUE_BYTES;
        let outline = Outline::of(&text, !large);
        let widest = (0..outline.len())
            .map(|line| outline.line(&text, line).chars().count())
            .max()
            .unwrap_or(0);
        self.prepared = Prepared {
            key,
            text,
            outline,
            large,
            widest,
        };
        self.markers = Some(Markers::new(input.this));
        self.folded.clear();
        self.cursor = 0;
        self.refresh_visible();
        self.find_matches();
    }

    pub fn refresh_visible(&mut self) {
        let outline = &self.prepared.outline;
        let mut visible = Vec::with_capacity(outline.len());
        let mut line = 0;
        while line < outline.len() {
            visible.push(line);
            line = match outline.folds.get(line).copied().flatten() {
                Some(end) if self.folded.contains(&line) => end.saturating_add(1),
                _ => line.saturating_add(1),
            };
        }
        self.visible = visible;
        if !self.visible.contains(&self.cursor) {
            let at = self.visible.partition_point(|line| *line < self.cursor);
            self.cursor = self.visible.get(at.saturating_sub(1)).copied().unwrap_or(0);
        }
    }

    /// Unfolds every fold that hides `line`.
    pub fn unfold_around(&mut self, line: usize) {
        let hiding = self
            .folded
            .iter()
            .copied()
            .filter(|start| {
                self.prepared
                    .outline
                    .folds
                    .get(*start)
                    .copied()
                    .flatten()
                    .is_some_and(|end| *start < line && line <= end)
            })
            .collect::<Vec<_>>();
        if !hiding.is_empty() {
            for start in hiding {
                self.folded.remove(&start);
            }
            self.refresh_visible();
        }
    }

    /// Finds every match of the find bar's text in every line, folded ones included (UX-108).
    pub fn find_matches(&mut self) {
        self.matches.clear();
        self.found_for = (self.find.query.clone(), self.find.match_case);
        if self.find.query.is_empty() {
            return;
        }
        let text = &self.prepared.text;
        for line in 0..self.prepared.outline.len() {
            let content = self.prepared.outline.line(text, line);
            for range in find_in(content, &self.find.query, self.find.match_case) {
                self.matches.push(Match { line, range });
            }
        }
    }

    /// Moves the current line to the current match.
    pub fn reveal_match(&mut self) {
        if let Some(line) = self.matches.get(self.find.current).map(|found| found.line) {
            self.go_to_line(line);
        }
    }

    pub fn step(&mut self, by: isize) {
        let at = self
            .visible
            .iter()
            .position(|line| *line == self.cursor)
            .unwrap_or(0);
        let target = at
            .saturating_add_signed(by)
            .min(self.visible.len().saturating_sub(1));
        self.cursor = self.visible.get(target).copied().unwrap_or(0);
        self.reveal = true;
    }
}

/// The byte ranges in `line` where `query` occurs, ignoring case unless `match_case`.
#[must_use]
pub fn find_in(line: &str, query: &str, match_case: bool) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    if query.is_empty() {
        return found;
    }
    let mut from = 0;
    while from < line.len() {
        let rest = line.get(from..).unwrap_or_default();
        let length = if match_case {
            rest.starts_with(query).then_some(query.len())
        } else {
            starts_with_ignoring_case(rest, query)
        };
        match length {
            Some(length) if length > 0 => {
                found.push(from..from.saturating_add(length));
                from = from.saturating_add(length);
            }
            _ => {
                from = from.saturating_add(rest.chars().next().map_or(1, char::len_utf8));
            }
        }
    }
    found
}

/// The length in bytes of the start of `text` that is `query` but for case.
fn starts_with_ignoring_case(text: &str, query: &str) -> Option<usize> {
    let mut length = 0_usize;
    let mut chars = text.chars();
    for wanted in query.chars() {
        let character = chars.next()?;
        if !character.to_lowercase().eq(wanted.to_lowercase()) {
            return None;
        }
        length = length.saturating_add(character.len_utf8());
    }
    Some(length)
}

/// The text is the project's data (SEC-091): the `Debug` form shows its size only.
impl std::fmt::Debug for Prepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.key)
            .field(&self.text.len())
            .field(&self.outline.len())
            .field(&self.large)
            .finish()
    }
}
