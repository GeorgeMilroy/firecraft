//! The JSON of many documents by their IDs (FS-027, UX-111). It is the text that the whole of them
//! would be written as, but each document is written by itself: one that comes is put in its
//! place, and the others are not written again. What is kept of each is only how long it is; its
//! text is written when it is drawn, searched or copied.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use firecraft_model::firestore::DatabaseName;
use firecraft_model::json::{Style, Value as Json, write};
use firecraft_model::typed_json::{encode_fields, plain_fields};

use super::json::{Outline, inert_json};
use super::json_state::JsonForm;
use super::line_marks::LineMarks;
use super::list::{List, Weigh};
use super::rows::DataRow;
use super::search::mark_of;
use crate::tokens::data::{LARGE_VALUE_BYTES, WRITTEN_BYTES, WRITTEN_KEPT};
use crate::wire;

thread_local! {
    static WRITTEN: Cell<u64> = const { Cell::new(0) };
    static MARKED_LINES: Cell<u64> = const { Cell::new(0) };
}

/// How many documents were written on this thread for a view to read their lines. Tests hold the
/// work for a frame to it; a build without debug assertions does not count.
#[must_use]
pub fn documents_written() -> u64 {
    WRITTEN.with(Cell::get)
}

/// How many lines were told from the others on this thread, like [`documents_written`].
#[must_use]
pub fn lines_marked() -> u64 {
    MARKED_LINES.with(Cell::get)
}

/// The names of Typed JSON's markers begin with it, so that a name that does has an object of its
/// own around it.
const MARKED: char = '$';

/// A document among the others.
#[derive(Clone)]
struct Entry {
    row: Arc<DataRow>,
    lines: usize,
    /// With the line breaks.
    bytes: usize,
}

impl Weigh for Entry {
    fn weight(&self) -> usize {
        self.lines
    }
}

/// See the module documentation. A copy is made at once.
#[derive(Clone)]
pub struct ListedJson {
    form: JsonForm,
    this: DatabaseName,
    /// By their IDs.
    entries: List<Entry>,
    /// Of all entries, without the commas between them.
    bytes: usize,
    /// The most characters a line has.
    widest: usize,
    /// How many IDs begin with [`MARKED`].
    marked: usize,
    /// Counts the changes, and the first line that the last one changed.
    changes: u64,
    changed_from: usize,
}

/// The documents are the project's data (SEC-091): counts only.
impl std::fmt::Debug for ListedJson {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(crate::wire!("listed_json"))
            .field(crate::wire!("entries"), &self.entries.len())
            .field(crate::wire!("bytes"), &self.bytes)
            .finish_non_exhaustive()
    }
}

impl ListedJson {
    #[must_use]
    pub fn new(form: JsonForm, this: DatabaseName) -> Self {
        Self {
            form,
            this,
            entries: List::default(),
            bytes: 0,
            widest: 0,
            marked: 0,
            changes: 0,
            changed_from: 0,
        }
    }

    #[must_use]
    pub const fn form(&self) -> JsonForm {
        self.form
    }

    /// Puts the documents `rows` in their places. One takes the place of another with its ID.
    pub fn add<'a>(&mut self, rows: impl Iterator<Item = &'a Arc<DataRow>>) {
        let wrapped = self.is_wrapped();
        let was_empty = self.entries.is_empty();
        let mut first = self.entries.len();
        for row in rows {
            let text = written(row, self.form, &self.this);
            let entry = Entry {
                row: row.clone(),
                lines: text.split('\n').count(),
                bytes: text.len().saturating_add(1),
            };
            let widest = text.split('\n').map(|line| line.chars().count()).max();
            // The comma after it.
            self.widest = self.widest.max(widest.unwrap_or(0).saturating_add(1));
            let place = self.entries.partition_point(|it| it.row.id < row.id);
            let there = self.entries.get(place);
            if there.is_some_and(|it| it.row.id == row.id)
                && let Some(gone) = self.entries.remove(place)
            {
                self.bytes = self.bytes.saturating_sub(gone.bytes);
            } else if row.id.starts_with(MARKED) {
                self.marked = self.marked.saturating_add(1);
            }
            self.bytes = self.bytes.saturating_add(entry.bytes);
            self.entries.insert(place, entry);
            first = first.min(place);
        }
        self.changes = self.changes.wrapping_add(1);
        self.changed_from = if wrapped == self.is_wrapped() && !was_empty {
            // The one before the first that is new has a comma now.
            let before = self.entries.weight_before(first.saturating_sub(1));
            self.head().saturating_add(before)
        } else {
            0
        };
    }

    /// The first line that is not as it was in `before`.
    #[must_use]
    pub const fn changed_since(&self, before: &Self) -> usize {
        if self.changes == before.changes.wrapping_add(1) {
            self.changed_from
        } else {
            0
        }
    }

    /// Whether an object around all of them says that a name that begins with `$` is no marker.
    fn is_wrapped(&self) -> bool {
        self.form == JsonForm::Typed && self.marked > 0
    }

    /// How many lines stand before the first document.
    fn head(&self) -> usize {
        usize::from(self.is_wrapped()).saturating_add(1)
    }

    /// The document that `line` is of, and the lines it is on; none for the lines around them all.
    #[must_use]
    pub fn document_at(&self, line: usize) -> Option<(&Arc<DataRow>, Range<usize>)> {
        let below = line.checked_sub(self.head())?;
        let (at, before) = self.entries.at_weight(below)?;
        let entry = self.entries.get(at)?;
        let first = self.head().saturating_add(before);
        Some((&entry.row, first..first.saturating_add(entry.lines)))
    }

    /// How many bytes the whole text has.
    fn size(&self) -> usize {
        let count = self.entries.len();
        if count == 0 {
            return EMPTY.len();
        }
        let commas = count.saturating_sub(1);
        let around = self.frame().into_iter().flatten().map(|line| line.len());
        let around = around.map(|line| line.saturating_add(1)).sum::<usize>();
        let indents = if self.is_wrapped() {
            self.entries.weight().saturating_mul(INDENT.len())
        } else {
            0
        };
        let all = [self.bytes, commas, around, indents];
        // No line break is after the last line.
        all.into_iter()
            .fold(0_usize, usize::saturating_add)
            .saturating_sub(1)
    }

    /// Whether the text is above 1 MiB, so that it is drawn without colors and folds.
    #[must_use]
    pub fn is_large(&self) -> bool {
        self.size() > LARGE_VALUE_BYTES
    }

    #[must_use]
    pub fn lines(&self) -> usize {
        if self.entries.is_empty() {
            return 1;
        }
        let around = self.head().saturating_add(self.head());
        self.entries.weight().saturating_add(around)
    }

    /// The most characters a line has, or a little more.
    #[must_use]
    pub fn widest(&self) -> usize {
        let indent = if self.is_wrapped() { INDENT.len() } else { 0 };
        self.widest.saturating_add(indent)
    }

    /// The lines before the documents, and those after them.
    fn frame(&self) -> [Vec<String>; 2] {
        if self.is_wrapped() {
            let name = format!("{INDENT}\"{MARKED}{}\": {{", wire!("map"));
            [
                vec!["{".to_owned(), name],
                vec![format!("{INDENT}}}"), "}".to_owned()],
            ]
        } else {
            [vec!["{".to_owned()], vec!["}".to_owned()]]
        }
    }

    /// The whole text.
    #[must_use]
    pub fn text(&self) -> String {
        if self.entries.is_empty() {
            return EMPTY.to_owned();
        }
        let [before, after] = self.frame();
        let mut text = String::with_capacity(self.size());
        for line in before {
            text.push_str(&line);
            text.push('\n');
        }
        for (at, entry) in self.entries.iter().enumerate() {
            let one = written(&entry.row, self.form, &self.this);
            for (nth, line) in one.split('\n').enumerate() {
                if nth > 0 {
                    text.push('\n');
                }
                if self.is_wrapped() {
                    text.push_str(INDENT);
                }
                text.push_str(line);
            }
            if at.saturating_add(1) < self.entries.len() {
                text.push(',');
            }
            text.push('\n');
        }
        text.push_str(&after.join("\n"));
        text
    }
}

const INDENT: &str = "  ";
const EMPTY: &str = "{}";

/// The lines of a document among the others, without the comma after it.
fn written(row: &DataRow, form: JsonForm, this: &DatabaseName) -> String {
    let fields = match form {
        JsonForm::Typed => encode_fields(&row.fields, this),
        JsonForm::Plain => plain_fields(&row.fields, this),
    };
    let alone = Json::Object(vec![(row.id.clone(), fields)]);
    let text = inert_json(&write(&alone, Style::Indented));
    let inner = text.strip_prefix("{\n").unwrap_or(&text);
    inner.strip_suffix("\n}").unwrap_or(inner).to_owned()
}

/// A document that was written.
struct Written {
    entry: usize,
    text: String,
    outline: Outline,
    marks: RefCell<LineMarks>,
}

/// The documents that are kept written.
#[derive(Default)]
struct Kept {
    /// The one that was read last at the end.
    written: Vec<Rc<Written>>,
    /// Those in view.
    shown: Range<usize>,
}

impl Kept {
    /// Lets go of what is too much. Those in view stay, however large: they are read again for
    /// the next frame. So does the one that was read last.
    fn let_go(&mut self) {
        let (mut others, mut bytes) = (0_usize, 0_usize);
        let mut stays: Vec<bool> = Vec::with_capacity(self.written.len());
        for written in self.written.iter().rev() {
            if self.shown.contains(&written.entry) {
                stays.push(true);
                continue;
            }
            bytes = bytes.saturating_add(written.text.len());
            stays.push(others == 0 || (others < WRITTEN_KEPT && bytes <= WRITTEN_BYTES));
            others = others.saturating_add(1);
        }
        self.written.retain(|_| stays.pop().unwrap_or_default());
    }
}

/// The lines of a [`ListedJson`] as a view reads them, which keeps the documents that it reads
/// over and over.
pub struct ListedLines {
    json: ListedJson,
    kept: RefCell<Kept>,
}

impl ListedLines {
    #[must_use]
    pub fn new(json: ListedJson) -> Self {
        Self {
            json,
            kept: RefCell::default(),
        }
    }

    #[must_use]
    pub const fn json(&self) -> &ListedJson {
        &self.json
    }

    /// Notes that `lines` are in view: the documents they are of are kept written.
    pub fn show(&self, lines: Range<usize>) {
        let entries = &self.json.entries;
        let of = |line: usize| {
            let below = line.saturating_sub(self.json.head());
            let found = entries.at_weight(below);
            found.map_or(entries.len(), |(at, _)| at)
        };
        let last = of(lines.end.saturating_sub(1));
        let mut kept = self.kept.borrow_mut();
        kept.shown = of(lines.start)..last.saturating_add(1);
        kept.let_go();
    }

    /// Where `lines` of `before` are now, by the document and the field each shows, in the same
    /// order; none for one that is not there any more. The lines of a document that was read anew
    /// are gone through once, however many of them are sought.
    #[must_use]
    pub fn lines_from(&self, before: &Self, lines: &[usize]) -> Vec<Option<usize>> {
        let mut anew: HashMap<usize, HashMap<u64, usize>> = HashMap::new();
        let found = lines
            .iter()
            .map(|line| self.line_from(before, *line, &mut anew));
        found.collect()
    }

    /// The same for one. `anew` holds the lines of the documents that were read anew, by the first
    /// line of each.
    fn line_from(
        &self,
        before: &Self,
        line: usize,
        anew: &mut HashMap<usize, HashMap<u64, usize>>,
    ) -> Option<usize> {
        let (now, then) = (&self.json, &before.json);
        let Some(below) = line.checked_sub(then.head()) else {
            return (line < now.head()).then_some(line);
        };
        let Some((at, start)) = then.entries.at_weight(below) else {
            let from_end = then.lines().checked_sub(line)?;
            return now.lines().checked_sub(from_end);
        };
        let was = then.entries.get(at)?;
        let place = now
            .entries
            .partition_point(|entry| entry.row.id < was.row.id);
        let entry = now.entries.get(place)?;
        if entry.row.id != was.row.id {
            return None;
        }
        let first = now.head().saturating_add(now.entries.weight_before(place));
        if Arc::ptr_eq(&entry.row, &was.row) {
            return Some(first.saturating_add(below.saturating_sub(start)));
        }
        let marks = anew.entry(first).or_insert_with(|| {
            let lines = first..first.saturating_add(entry.lines);
            lines.map(|line| (self.mark(line), line)).collect()
        });
        marks.get(&before.mark(line)).copied()
    }

    fn entry(&self, at: usize) -> Option<Rc<Written>> {
        let mut kept = self.kept.borrow_mut();
        if let Some(place) = kept.written.iter().position(|it| it.entry == at) {
            let found = kept.written.remove(place);
            kept.written.push(found.clone());
            return Some(found);
        }
        let entry = self.json.entries.get(at)?;
        // As it is alone, which is what its lines are known by.
        let text = written(&entry.row, self.json.form, &self.json.this);
        let text = format!("{{\n{text}\n}}");
        let found = Rc::new(Written {
            entry: at,
            outline: Outline::of(&text, false),
            text,
            marks: RefCell::default(),
        });
        if cfg!(debug_assertions) {
            WRITTEN.with(|written| written.set(written.get().saturating_add(1)));
        }
        kept.written.push(found.clone());
        kept.let_go();
        Some(found)
    }

    /// The document that `line` is of, and which of its lines it is, counted from 1.
    fn within(&self, line: usize) -> Option<(Rc<Written>, usize)> {
        let below = line.checked_sub(self.json.head())?;
        let (at, before) = self.json.entries.at_weight(below)?;
        let nth = below.saturating_sub(before).saturating_add(1);
        Some((self.entry(at)?, nth))
    }

    /// The text of `line`.
    #[must_use]
    pub fn line(&self, line: usize) -> String {
        if self.json.entries.is_empty() {
            return EMPTY.to_owned();
        }
        let Some((written, nth)) = self.within(line) else {
            let [before, after] = self.json.frame();
            if let Some(text) = before.get(line) {
                return text.clone();
            }
            let documents = self.json.entries.weight();
            let after_them = line.saturating_sub(before.len()).saturating_sub(documents);
            return after.get(after_them).cloned().unwrap_or_default();
        };
        let mut text = String::new();
        if self.json.is_wrapped() {
            text.push_str(INDENT);
        }
        text.push_str(written.outline.line(&written.text, nth));
        // Its last line is before the end of the object around it.
        let is_last = nth.saturating_add(1) == written.outline.len().saturating_sub(1);
        if is_last && written.entry.saturating_add(1) < self.json.entries.len() {
            text.push(',');
        }
        text
    }

    /// What tells `line` from the others by the document and the field it shows.
    #[must_use]
    pub fn mark(&self, line: usize) -> u64 {
        if cfg!(debug_assertions) {
            MARKED_LINES.with(|marked| marked.set(marked.get().saturating_add(1)));
        }
        let of = |written: &Written, nth: usize| {
            let mut marks = written.marks.borrow_mut();
            marks.of(&written.text, &written.outline, nth)
        };
        if let Some((written, nth)) = self.within(line) {
            return of(&written, nth);
        }
        // The first and the last line are those of the object around any of them.
        let last = self.json.lines().saturating_sub(1);
        match self.entry(0) {
            Some(written) if line == 0 => of(&written, 0),
            Some(written) if line == last => of(&written, written.outline.len().saturating_sub(1)),
            _ => mark_of(&line.min(self.json.head())),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use firecraft_model::firestore::{DatabaseName, Map, Value};
    use firecraft_testkit::covers;

    use super::{ListedJson, ListedLines, WRITTEN_BYTES, documents_written, lines_marked};
    use crate::data_views::json::{Outline, plain_value_text, value_text};
    use crate::data_views::json_state::JsonForm;
    use crate::data_views::line_marks::LineMarks;
    use crate::data_views::rows::DataRow;

    fn this() -> DatabaseName {
        DatabaseName::new("demo-project", "(default)").unwrap()
    }

    fn row(id: &str, fields: &[(&str, Value)]) -> Arc<DataRow> {
        let fields = fields.iter().cloned();
        Arc::new(DataRow {
            mark: None,
            gone: None,
            id: id.to_owned(),
            fields: fields
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
            metadata: Vec::new(),
        })
    }

    fn whole(rows: &[Arc<DataRow>], form: JsonForm) -> String {
        let all: Map = rows
            .iter()
            .map(|row| (row.id.clone(), Value::Map(row.fields.clone())))
            .collect();
        match form {
            JsonForm::Typed => value_text(&Value::Map(all), &this()),
            JsonForm::Plain => plain_value_text(&Value::Map(all), &this()),
        }
    }

    #[test]
    fn it_is_the_text_of_them_all_whichever_way_they_came() {
        covers!("FS-027");
        let inner: Map = [("$x".to_owned(), Value::Null)].into_iter().collect();
        let tags = Value::Array(vec![Value::Integer(1), Value::String("a\nb".into())]);
        let rows = [
            row("m", &[("a", Value::Integer(1)), ("tags", tags)]),
            row("z", &[]),
            row("\u{202e}b", &[("name", Value::String("\u{200b}ä".into()))]),
            row("a", &[("map", Value::Map(inner.clone()))]),
            // It was read again after it changed.
            row("m", &[("a", Value::Double(2.0))]),
            row("$one", &[("$field", Value::Boolean(true))]),
            row("b", &[("empty", Value::Map(Map::new()))]),
        ];
        for form in [JsonForm::Typed, JsonForm::Plain] {
            let mut json = ListedJson::new(form, this());
            assert_eq!(json.text(), whole(&[], form));
            for at in 0..rows.len() {
                let before = json.clone();
                json.add(rows[at..=at].iter());
                let text = whole(&rows[..=at], form);
                assert_eq!(json.text(), text);
                assert_eq!(json.size(), text.len());
                let lines: Vec<&str> = text.split('\n').collect();
                assert_eq!(json.lines(), lines.len());
                let widest = lines.iter().map(|line| line.chars().count()).max();
                assert!(json.widest() >= widest.unwrap());
                // Line by line, from the end.
                let view = ListedLines::new(json.clone());
                for (line, text) in lines.iter().enumerate().rev() {
                    assert_eq!(view.line(line), *text, "line {line}");
                }
                assert_eq!(view.line(lines.len()), "");
                // What stands before the first change is as it was.
                let same = json.changed_since(&before);
                let old = before.text();
                let old = old.split('\n').take(same);
                assert!(old.eq(lines.iter().copied().take(same)));
            }
        }
    }

    #[test]
    fn a_line_is_known_as_in_the_whole_text() {
        covers!("FS-027");
        let tags = Value::Array(vec![Value::Integer(1), Value::Integer(1)]);
        let rows = ["c", "a", "b"].map(|id| row(id, &[("tags", tags.clone())]));
        let mut json = ListedJson::new(JsonForm::Typed, this());
        json.add(rows.iter());
        let text = json.text();
        let outline = Outline::of(&text, false);
        let mut marks = LineMarks::default();
        let view = ListedLines::new(json);
        for line in (0..outline.len()).rev() {
            assert_eq!(view.mark(line), marks.of(&text, &outline, line), "{line}");
        }
    }

    /// `count` documents, each of 5 lines, the first of which holds `bytes`.
    fn long(count: usize, bytes: usize) -> ListedJson {
        let rows: Vec<_> = (0..count)
            .map(|at| {
                let text = Value::String("x".repeat(bytes));
                let more = ["b", "c"].map(|name| (name, Value::Null));
                row(&format!("{at:04}"), &[&[("a", text)][..], &more].concat())
            })
            .collect();
        let mut json = ListedJson::new(JsonForm::Typed, this());
        json.add(rows.iter());
        json
    }

    #[test]
    fn what_is_in_view_is_written_once_however_much_it_is() {
        covers!("FS-027");
        let view = ListedLines::new(long(81, 600_000));
        let frame = |from: usize| {
            let before = documents_written();
            let lines = from..from.saturating_add(100);
            view.show(lines.clone());
            for line in lines {
                assert!(!view.line(line).is_empty());
            }
            documents_written().saturating_sub(before)
        };
        // A build without debug assertions does not count.
        let counted = |written: u64| if cfg!(debug_assertions) { written } else { 0 };
        // More than are kept besides, by their number and by their bytes.
        assert_eq!(frame(1), counted(20));
        assert_eq!(frame(1), 0);
        assert_eq!(frame(2), counted(1), "the first line of one more");
        assert_eq!(frame(6), 0);
        assert_eq!(frame(1), 0, "those just out of view are there");
        // What is out of view is let go.
        frame(300);
        let kept = view.kept.borrow();
        let others = kept.written.iter().filter(|it| it.entry < 59);
        let bytes: usize = others.map(|it| it.text.len()).sum();
        assert!(kept.written.len() < 32, "{}", kept.written.len());
        assert!((1..=WRITTEN_BYTES).contains(&bytes), "{bytes}");
    }

    #[test]
    fn a_line_is_found_again_among_other_documents() {
        covers!("FS-027");
        let tags = Value::Array(vec![Value::Integer(1), Value::Integer(1)]);
        let rows = ["b", "d", "$f"].map(|id| row(id, &[("n", Value::Null), ("t", tags.clone())]));
        let mut json = ListedJson::new(JsonForm::Plain, this());
        json.add(rows.iter());
        let before = ListedLines::new(json.clone());
        let changed = row("d", &[("a", Value::Null), ("n", Value::Null)]);
        json.add([&row("a", &[]), &row("c", &[("n", Value::Null)]), &changed].into_iter());
        let now = ListedLines::new(json);
        let mut gone = Vec::new();
        let lines: Vec<usize> = (0..before.json().lines()).collect();
        for (line, found) in lines.iter().copied().zip(now.lines_from(&before, &lines)) {
            match found {
                Some(found) => assert_eq!(now.mark(found), before.mark(line), "{line}"),
                None => gone.push(before.line(line).trim().to_owned()),
            }
        }
        // The field that the one document has no more.
        assert_eq!(gone, ["\"t\": [", "1,", "1", "]"]);
    }

    #[test]
    fn many_lines_are_found_again_in_one_pass_over_their_document() {
        covers!("FS-027");
        const COUNT: i64 = 500;
        let long = |first: i64| {
            let items = (first..COUNT).map(Value::Integer).collect();
            row("long", &[("items", Value::Array(items))])
        };
        let mut json = ListedJson::new(JsonForm::Plain, this());
        json.add([long(0)].iter());
        let before = ListedLines::new(json.clone());
        json.add([long(1)].iter());
        let now = ListedLines::new(json);
        let lines: Vec<usize> = (0..before.json().lines()).collect();
        let marked = lines_marked();
        let found = now.lines_from(&before, &lines);
        let spent = lines_marked().saturating_sub(marked);
        // One element fewer: the last place of the array is not there any more.
        assert_eq!(found.iter().filter(|line| line.is_none()).count(), 1);
        let count = u64::try_from(lines.len()).unwrap();
        assert!(spent <= count.saturating_mul(2), "{spent} for {count}");
    }

    #[test]
    fn a_line_leads_to_its_document() {
        covers!("FS-027");
        for ids in [["a", "b"], ["$a", "b"]] {
            let rows = ids.map(|id| row(id, &[("n", Value::Null)]));
            let mut json = ListedJson::new(JsonForm::Typed, this());
            assert!(json.document_at(0).is_none());
            json.add(rows.iter());
            let text = json.text();
            let mut inside = None;
            for (at, line) in text.split('\n').enumerate() {
                let opens = ids
                    .iter()
                    .find(|id| line.contains(&format!("\"{id}\": {{")));
                inside = opens.copied().or(inside);
                let found = json.document_at(at);
                assert_eq!(
                    found.as_ref().map(|(row, _)| row.id.as_str()),
                    inside,
                    "{line}"
                );
                let first = found.is_some_and(|(_, lines)| lines.start == at);
                assert_eq!(first, opens.is_some(), "{line}");
                // Its last line, before which the null stands.
                if line.trim_start().starts_with('}') {
                    inside = None;
                }
            }
        }
    }

    #[test]
    fn what_comes_last_changes_only_the_end() {
        covers!("FS-027");
        let mut json = ListedJson::new(JsonForm::Typed, this());
        let rows: Vec<_> = (0..200)
            .map(|at| row(&format!("{at:04}"), &[("n", Value::Integer(at))]))
            .collect();
        json.add(rows[..199].iter());
        let before = json.clone();
        json.add(rows[199..].iter());
        // The document before it, which has a comma now.
        assert_eq!(
            json.changed_since(&before),
            before.lines().saturating_sub(4)
        );
        let mut later = json.clone();
        later.add(rows[..1].iter());
        assert_eq!(later.changed_since(&before), 0, "more than one change ago");
    }
}
