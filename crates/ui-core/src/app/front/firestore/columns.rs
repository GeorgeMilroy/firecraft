//! The layout of the columns of a table, remembered for each resource pattern and shared by every
//! connection and database (UX-101). Every tab of a pattern shows the same layout: a change made
//! in one is taken over by the others.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use firecraft_engine::commands::data_views::{
    GetLayout, GetLayoutOutput, GetLayoutParams, Layout, SaveLayout, SaveLayoutOutput,
    SaveLayoutParams,
};
use firecraft_engine::commands::view_state::{MAX_VIEW_BYTES, Service, VIEW_TOO_LARGE};
use firecraft_engine::settings;
use firecraft_i18n::tr;
use firecraft_model::firestore::FieldPath;
use firecraft_model::json::{Limits, Number, Style, Value, read, write};

use super::query::index::part_of;
use super::running::{Reader, Running};
use crate::app::view::{ErrorReport, report};
use crate::data_views::layout::{ColumnKey, ColumnLayout, LayoutColumn};
use crate::data_views::previews::RecordPreview;
use crate::data_views::rows::{MAX_SORT_KEYS, SortKey};
use crate::tokens::data::{COLUMN_MAX, COLUMN_MIN, LAYOUT_JSON_DEPTH};
use crate::wire;

/// What the user does to the columns of a table, or to what else its layout holds. The names in it are the project's; its `Debug`
/// form shows none (SEC-091).
#[derive(Clone, Debug, PartialEq)]
pub enum Arrange {
    /// Hides the column, or shows it again.
    Hide(ColumnKey, bool),
    /// Keeps the column at the left edge, or lets it scroll.
    Pin(ColumnKey, bool),
    /// Changes places with the column drawn to the left when true, or to the right.
    Step(ColumnKey, bool),
    /// Goes next to another column, after it when true.
    Place(ColumnKey, ColumnKey, bool),
    /// Has this width, in points, or the automatic one.
    Width(ColumnKey, Option<f32>),
    /// Is there, whether or not a loaded row has the field (UX-200).
    Add(ColumnKey),
    /// Is there only as the rows bring it.
    Remove(ColumnKey),
    /// Has a column for each field of its maps, or is one cell again (UX-106).
    Split(ColumnKey, bool),
    /// Every map is one cell again.
    UnsplitAll,
    /// Every column is shown again, as a table shows them that nobody arranged. The preview is
    /// not a column, and stays.
    Reset,
    /// A closed document of the tree shows this on its line, or what the settings say (UX-209).
    Preview(Option<Arc<RecordPreview>>),
    /// The name column of the tree is this wide, in points, or as wide as what it shows (UX-208).
    NameWidth(Option<f32>),
}

/// Widths come from the pointer and from what was read, and are numbers both times.
impl Eq for Arrange {}

/// A change of the layout, in one table.
pub(super) struct Arranging {
    pub how: Arrange,
    /// The columns that the table has.
    pub found: Vec<ColumnKey>,
    /// The layout after it.
    pub layout: ColumnLayout,
}

/// `layout` after `how`, in a table with the columns `found`; none when that changes nothing.
pub(super) fn arranged(
    layout: &ColumnLayout,
    how: &Arrange,
    found: &[ColumnKey],
) -> Option<ColumnLayout> {
    let named = match how {
        Arrange::Hide(key, _) | Arrange::Pin(key, _) | Arrange::Step(key, _) => vec![key],
        Arrange::Width(key, _) | Arrange::Add(key) | Arrange::Split(key, _) => vec![key],
        Arrange::Place(key, target, _) => vec![key, target],
        Arrange::Remove(_)
        | Arrange::UnsplitAll
        | Arrange::Reset
        | Arrange::Preview(_)
        | Arrange::NameWidth(_) => Vec::new(),
    };
    let mut after = layout.over(found);
    named
        .into_iter()
        .for_each(|key| after.ensure(key.clone(), false));
    let before = after.clone();
    match how {
        Arrange::Hide(key, hidden) => after.set_hidden(key, *hidden),
        Arrange::Pin(key, pinned) => after.set_pinned(key, *pinned),
        Arrange::Step(key, left) => {
            after.move_shown(key, *left);
        }
        Arrange::Place(key, target, last) => {
            after.move_to(key, target, *last);
        }
        Arrange::Width(key, width) => after.set_width(key, *width),
        Arrange::Add(key) => after.add(key),
        // The rows bring it again when they have it.
        Arrange::Remove(key) => after.columns.retain(|column| column.key != *key),
        Arrange::Split(key, true) => after.split(key, Vec::new()),
        Arrange::Split(key, false) => after.unsplit(key),
        Arrange::UnsplitAll => after.unsplit_all(),
        Arrange::Reset => after.columns = ColumnLayout::automatic().over(found).columns,
        Arrange::Preview(preview) => after.preview.clone_from(preview),
        Arrange::NameWidth(width) => after.name_width = width.map(in_range),
    }
    if after == before {
        return None;
    }
    let left: HashSet<&ColumnKey> = after.columns.iter().map(|column| &column.key).collect();
    let found: Vec<ColumnKey> = found
        .iter()
        .filter(|it| left.contains(it))
        .cloned()
        .collect();
    let there: HashSet<&ColumnKey> = found.iter().collect();
    for column in &mut after.columns {
        column.unseen = if there.contains(&column.key) {
            0
        } else {
            column.unseen.saturating_add(1)
        };
    }
    let differing = after.clone().differing();
    // Left out, a column comes back where the rows bring it, which is to be where it stands.
    let stands = |layout: &ColumnLayout| {
        let keys = layout.columns.iter().map(|column| column.key.clone());
        keys.filter(|key| there.contains(key)).collect::<Vec<_>>()
    };
    let same = stands(&differing.over(&found)) == stands(&after);
    Some(if same { differing } else { after })
}

/// What is remembered for one pattern.
#[derive(Default)]
struct Remembered {
    /// Counts what tabs are to take over.
    version: u64,
    layout: Option<ColumnLayout>,
    /// The preview as it is kept, with what a later build added to it, which saving must not lose.
    preview: String,
    /// It was read once.
    read: bool,
    reading: Option<Running<GetLayoutOutput>>,
    saving: Option<Running<SaveLayoutOutput>>,
    /// The user changed it since it was last sent.
    unsaved: bool,
    /// What the user changed before it was read, in a table with these columns: it is changed so
    /// in what was kept, once that is there.
    changed: Vec<Arrange>,
    found: Vec<ColumnKey>,
}

/// The layouts of the patterns that tabs show.
#[derive(Default)]
pub(super) struct Layouts {
    of: HashMap<String, Remembered>,
    versions: u64,
}

impl Layouts {
    fn next(&mut self) -> u64 {
        self.versions = self.versions.wrapping_add(1);
        self.versions
    }

    /// The layout of `pattern` with its version; none until it is known.
    pub(super) fn get(&self, pattern: &str) -> Option<(u64, Option<&ColumnLayout>)> {
        let of = self.of.get(pattern)?;
        (of.version > 0).then_some((of.version, of.layout.as_ref()))
    }

    /// Takes over a change that the user made, to be remembered.
    pub(super) fn put(&mut self, pattern: &str, change: Arranging) {
        let version = self.next();
        let of = self.of.entry(pattern.to_owned()).or_default();
        of.version = version;
        of.layout = Some(change.layout);
        of.unsaved = true;
        if !of.read {
            of.changed.push(change.how);
            of.found = change.found;
        }
    }

    /// Reads and saves what is due for the patterns `used`, and lets go of the others. Why a
    /// layout is not remembered, when it is not.
    pub(super) fn follow(&mut self, engine: &Reader, used: HashSet<String>) -> Vec<ErrorReport> {
        let mut failed = Vec::new();
        for (pattern, of) in &mut self.of {
            if let Some(result) = of.reading.as_mut().and_then(Running::ended) {
                of.reading = None;
                match result {
                    Ok(output) => {
                        of.read = true;
                        let layout = output.layout;
                        let mut columns = layout.as_ref().and_then(|it| from_json(&it.columns));
                        of.preview = layout.map_or_else(String::new, |it| it.preview);
                        columns = with_tree(columns, part_of(&of.preview).as_ref());
                        // What the user did meanwhile is newer, of the columns it was done to.
                        let changed = std::mem::take(&mut of.changed);
                        if columns.is_none() && !changed.is_empty() {
                            // Nothing was kept: it was done to what the tab showed.
                            columns = of.layout.take();
                        } else {
                            for how in changed {
                                let before = columns.take().unwrap_or_default();
                                columns = arranged(&before, &how, &of.found).or(Some(before));
                            }
                        }
                        of.layout = columns;
                        self.versions = self.versions.wrapping_add(1);
                        of.version = self.versions;
                    }
                    // Nothing is written over what could not be read: it is read again with the
                    // next change.
                    Err(error) if of.unsaved => {
                        of.unsaved = false;
                        failed.push(not_remembered(&error));
                    }
                    Err(error) => failed.push(not_read(&error)),
                }
            }
            if let Some(result) = of.saving.as_mut().and_then(Running::ended) {
                of.saving = None;
                if let Err(error) = result {
                    failed.push(not_remembered(&error));
                }
            }
            if !of.unsaved || of.reading.is_some() || of.saving.is_some() {
                continue;
            }
            if !of.read {
                of.reading = Some(ask(engine, pattern));
            } else if let Some(layout) = &of.layout {
                of.unsaved = false;
                of.preview = preview_text(&of.preview, layout);
                of.saving = Some(engine.call::<SaveLayout>(SaveLayoutParams {
                    service: Service::Firestore,
                    pattern: pattern.clone(),
                    layout: Layout {
                        columns: kept(layout, MAX_VIEW_BYTES.saturating_sub(of.preview.len())),
                        preview: of.preview.clone(),
                    },
                }));
            }
        }
        self.of
            .retain(|pattern, of| used.contains(pattern) || of.unsaved || of.saving.is_some());
        for pattern in used {
            self.of
                .entry(pattern)
                .or_insert_with_key(|pattern| Remembered {
                    reading: Some(ask(engine, pattern)),
                    ..Remembered::default()
                });
        }
        failed
    }
}

fn ask(engine: &Reader, pattern: &str) -> Running<GetLayoutOutput> {
    engine.call::<GetLayout>(GetLayoutParams {
        service: Service::Firestore,
        pattern: pattern.to_owned(),
    })
}

fn not_remembered(error: &firecraft_model::Error) -> ErrorReport {
    if error.code() == VIEW_TOO_LARGE {
        let what = tr!(
            "The layout of the columns is not remembered: with all that differs from the usual \
             one it is longer than 64 KiB. It holds until the tab closes."
        );
        return ErrorReport {
            next_step: tr!("Show more of the hidden columns, or reset the columns."),
            ..report(error, &what)
        };
    }
    let what = tr!("The layout of the columns is not remembered: it holds until the tab closes.");
    report(error, &what)
}

fn not_read(error: &firecraft_model::Error) -> ErrorReport {
    let what = tr!(
        "The layout of the columns could not be read. Every column is shown, the hidden ones too, \
         and the layout that is kept stays as it is."
    );
    report(error, &what)
}

/// The pattern of the collection at `path`, its documents' IDs replaced, or of every collection
/// with the ID of that one (spec 006, section 8).
pub(super) fn pattern(path: &str, group: bool) -> String {
    let segments: Vec<&str> = path.split('/').collect();
    if group {
        let id = segments.last().copied().unwrap_or_default();
        return format!("**/{id}");
    }
    // The IDs of collections and of documents take turns.
    let mut of_document = true;
    let segments = segments.into_iter().map(|id| {
        of_document = !of_document;
        if of_document { "{}" } else { id }
    });
    segments.collect::<Vec<_>>().join("/")
}

/// Whether the user arranged anything in `layout`.
pub(super) fn is_arranged(layout: &ColumnLayout) -> bool {
    layout.preview.is_some() || layout.name_width.is_some() || has_arranged_columns(layout)
}

pub(super) fn has_arranged_columns(layout: &ColumnLayout) -> bool {
    layout.columns.iter().any(|column| !column.is_automatic())
}

/// The member of a kept preview that says what a closed document shows.
const RECORD: &str = wire!("record");

/// The member that says how wide the name column of the tree is.
const NAME_WIDTH: &str = wire!("name_width");

/// A width as a column can have it.
fn in_range(width: f32) -> f32 {
    width.clamp(COLUMN_MIN, COLUMN_MAX)
}

/// The same of a number that was kept.
fn width_from(number: &Number) -> Option<f32> {
    let width = number.as_f64()?;
    let width = width.clamp(f64::from(COLUMN_MIN), f64::from(COLUMN_MAX));
    #[allow(
        clippy::cast_possible_truncation,
        reason = "held between two small numbers"
    )]
    Some(width as f32)
}

/// Puts what `layout` says of the tree among `members`, the preview of a view or a layout as it is
/// kept, or takes it out: what a closed document shows, and how wide the names are.
pub(super) fn put_tree(members: &mut Vec<(String, Value)>, layout: Option<&ColumnLayout>) {
    members.retain(|(name, _)| name != RECORD && name != NAME_WIDTH);
    let width = layout.and_then(|layout| layout.name_width);
    let width = width.and_then(|width| Number::from_f64(f64::from(width.round())));
    members.extend(width.map(|width| (NAME_WIDTH.to_owned(), Value::Number(width))));
    let Some(preview) = layout.and_then(|layout| layout.preview.as_deref()) else {
        return;
    };
    let text = |text: String| Value::String(text);
    let of = |name: &str, value| Value::Object(vec![(name.to_owned(), value)]);
    let value = match preview.as_kept() {
        settings::RecordPreview::None => text(wire!("none").to_owned()),
        settings::RecordPreview::Whole => text(wire!("whole").to_owned()),
        settings::RecordPreview::Fields(paths) => of(
            wire!("fields"),
            Value::Array(paths.into_iter().map(text).collect()),
        ),
        settings::RecordPreview::Template(template) => of(wire!("template"), text(template)),
    };
    members.push((RECORD.to_owned(), value));
}

/// The preview that [`put_tree`] put into `kept`; none when there is none that this build knows.
fn preview_in(kept: &Value) -> Option<Arc<RecordPreview>> {
    let kept = kept.get(RECORD)?;
    let read = match kept.as_str() {
        Some(name) if name == wire!("none") => settings::RecordPreview::None,
        Some(name) if name == wire!("whole") => settings::RecordPreview::Whole,
        Some(_) => return None,
        None => {
            if let Some(paths) = kept.get(wire!("fields")).and_then(Value::as_array) {
                let paths = paths.iter().map(|path| path.as_str().map(str::to_owned));
                settings::RecordPreview::Fields(paths.collect::<Option<_>>()?)
            } else {
                let template = kept.get(wire!("template")).and_then(Value::as_str)?;
                settings::RecordPreview::Template(template.to_owned())
            }
        }
    };
    RecordPreview::from_kept(&read).map(Arc::new)
}

/// The width that it put there.
fn name_width_in(kept: &Value) -> Option<f32> {
    width_from(kept.get(NAME_WIDTH)?.as_number()?)
}

/// `layout` with what `kept` says of the tree.
pub(super) fn with_tree(
    layout: Option<ColumnLayout>,
    kept: Option<&Value>,
) -> Option<ColumnLayout> {
    let (preview, name_width) = (kept.and_then(preview_in), kept.and_then(name_width_in));
    if preview.is_none() && name_width.is_none() {
        return layout;
    }
    Some(ColumnLayout {
        preview,
        name_width,
        ..layout.unwrap_or_else(ColumnLayout::automatic)
    })
}

/// `kept`, the preview of a layout as it is kept, once the tree is as `layout` says. What a later
/// build added stays as it is.
fn preview_text(kept: &str, layout: &ColumnLayout) -> String {
    let before = part_of(kept);
    let preview = before.as_ref().and_then(preview_in);
    let width = before.as_ref().and_then(name_width_in);
    if preview == layout.preview && width == layout.name_width.map(f32::round) {
        return kept.to_owned();
    }
    let mut members = match before {
        Some(Value::Object(members)) => members,
        _ => Vec::new(),
    };
    put_tree(&mut members, Some(layout));
    if members.is_empty() {
        return String::new();
    }
    write(&Value::Object(members), Style::Compact)
}

/// Which column it is, as it is kept.
fn key_json(key: &ColumnKey) -> (String, Value) {
    match key {
        ColumnKey::Id => (wire!("id").to_owned(), Value::Bool(true)),
        ColumnKey::Field(path) => (wire!("field").to_owned(), Value::String(path.format())),
        ColumnKey::Metadata(key) => (wire!("metadata").to_owned(), Value::String(key.clone())),
    }
}

/// The column that [`key_json`] wrote among the members of `json`; none when it cannot be told.
fn key_from(json: &Value) -> Option<ColumnKey> {
    let text = |name: &str| json.get(name).and_then(Value::as_str);
    if json.get(wire!("id")).and_then(Value::as_bool) == Some(true) {
        return Some(ColumnKey::Id);
    }
    match text(wire!("field")) {
        Some(path) => FieldPath::parse(path).ok().map(ColumnKey::Field),
        None => text(wire!("metadata")).map(|key| ColumnKey::Metadata(key.to_owned())),
    }
}

/// The order of the loaded rows as the session keeps it: by which columns, and which way.
pub(super) fn sort_json(sort: &[SortKey]) -> String {
    let keys = sort.iter().map(|key| {
        let mut members = vec![key_json(&key.column)];
        if key.descending {
            members.push((wire!("descending").to_owned(), Value::Bool(true)));
        }
        Value::Object(members)
    });
    write(&Value::Array(keys.collect()), Style::Compact)
}

/// Reads what [`sort_json`] wrote; what is not of that form is no order.
pub(super) fn sort_from(text: &str) -> Vec<SortKey> {
    let Some(kept) = parsed(text) else {
        return Vec::new();
    };
    let keys = kept.as_array().unwrap_or_default().iter();
    let keys = keys.take(MAX_SORT_KEYS).filter_map(|json| {
        let descending = json.get(wire!("descending")).and_then(Value::as_bool);
        Some(SortKey {
            column: key_from(json)?,
            descending: descending == Some(true),
        })
    });
    let mut sort: Vec<SortKey> = Vec::new();
    for key in keys {
        // A column orders the rows once.
        if !sort.iter().any(|known| known.column == key.column) {
            sort.push(key);
        }
    }
    sort
}

fn parsed(text: &str) -> Option<Value> {
    let limits = Limits {
        max_bytes: MAX_VIEW_BYTES,
        max_depth: LAYOUT_JSON_DEPTH,
    };
    read(text.as_bytes(), limits).ok()
}

/// A column as it is kept, with what is not as usual.
fn column_json(column: &LayoutColumn) -> Value {
    let flag = |name: &str, on: bool| on.then(|| (name.to_owned(), Value::Bool(true)));
    let width = column.width.and_then(|width| {
        let number = Number::from_f64(f64::from(width.round()))?;
        Some((wire!("width").to_owned(), Value::Number(number)))
    });
    let unseen = (column.unseen > 0)
        .then(|| Number::from_f64(f64::from(column.unseen)))
        .flatten()
        .map(|number| (wire!("unseen").to_owned(), Value::Number(number)));
    let mut members = vec![key_json(&column.key)];
    members.extend(width);
    members.extend(flag(wire!("hidden"), column.hidden));
    members.extend(flag(wire!("pinned"), column.pinned));
    members.extend(flag(wire!("split"), column.split));
    members.extend(flag(wire!("added"), column.added));
    members.extend(flag(wire!("placed"), column.placed));
    members.extend(unseen);
    Value::Object(members)
}

/// The layout as it is kept: the columns in their order. Where it takes more than `room` bytes
/// it goes without those that the rows had longest ago; those they have stay.
pub(super) fn kept(layout: &ColumnLayout, room: usize) -> String {
    let columns = layout.columns.iter().map(|column| {
        let json = column_json(column);
        // With the comma after it.
        let size = write(&json, Style::Compact).len().saturating_add(1);
        (column, json, size)
    });
    let mut columns: Vec<_> = columns.collect();
    let sizes = columns.iter().map(|(_, _, size)| *size);
    // The brackets, less the comma that the last has not.
    let mut size = sizes.sum::<usize>().saturating_add(1);
    let mut oldest: Vec<_> = columns.iter().map(|(it, _, size)| (*it, *size)).collect();
    oldest.sort_by_key(|(column, _)| std::cmp::Reverse(column.unseen));
    let mut forgotten = HashSet::new();
    for (column, its) in oldest {
        if size <= room || column.unseen == 0 {
            break;
        }
        size = size.saturating_sub(its);
        forgotten.insert(&column.key);
    }
    columns.retain(|(column, ..)| !forgotten.contains(&column.key));
    let columns = columns.into_iter().map(|(_, json, _)| json);
    write(&Value::Array(columns.collect()), Style::Compact)
}

/// Reads what [`kept`] wrote. What is not of that form is no layout, and a column that cannot
/// be told is left out.
pub(super) fn from_json(text: &str) -> Option<ColumnLayout> {
    let kept = parsed(text)?;
    let mut layout = ColumnLayout::default();
    let mut seen = HashSet::new();
    for column in kept.as_array()? {
        let flag = |name: &str| column.get(name).and_then(Value::as_bool) == Some(true);
        let Some(key) = key_from(column) else {
            continue;
        };
        if !seen.insert(key.clone()) {
            continue;
        }
        let width = column.get(wire!("width")).and_then(Value::as_number);
        let width = width.and_then(width_from);
        layout.columns.push(LayoutColumn {
            // The ID is always there to tell the documents apart.
            hidden: flag(wire!("hidden")) && key != ColumnKey::Id,
            width,
            pinned: flag(wire!("pinned")),
            split: flag(wire!("split")),
            added: flag(wire!("added")) && key != ColumnKey::Id,
            placed: flag(wire!("placed")),
            unseen: column
                .get(wire!("unseen"))
                .and_then(Value::as_number)
                .and_then(Number::as_u64)
                .and_then(|count| u32::try_from(count).ok())
                .unwrap_or_default(),
            key,
        });
    }
    if layout.get(&ColumnKey::Id).is_none() {
        let id = ColumnLayout::automatic().columns;
        layout.columns.splice(0..0, id);
    }
    Some(layout)
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::*;

    #[test]
    fn a_layout_reads_back_as_it_was_kept() {
        covers!("FS-022");
        let mut layout = ColumnLayout::automatic();
        for name in ["a.b", "x"] {
            layout.ensure(ColumnKey::Field(FieldPath::of(name).unwrap()), name == "x");
        }
        layout.ensure(ColumnKey::Metadata("created".into()), true);
        layout.set_pinned(&ColumnKey::Id, false);
        layout.set_width(&ColumnKey::Id, Some(200.0));
        let text = kept(&layout, MAX_VIEW_BYTES);
        assert_eq!(
            text,
            r#"[{"id":true,"width":200},{"field":"`a.b`"},{"field":"x","hidden":true},{"metadata":"created","hidden":true}]"#
        );
        assert_eq!(from_json(&text), Some(layout));
    }

    #[test]
    fn what_was_kept_otherwise_hides_no_id_and_gives_no_odd_width() {
        covers!("FS-022");
        assert_eq!(from_json(""), None);
        assert_eq!(from_json("{}"), None);
        assert_eq!(from_json("[]"), Some(ColumnLayout::automatic()));
        let read = from_json(
            r#"[{"field":"a","width":9000},{"field":"a"},{"field":"..","x":1},7,
                {"id":true,"hidden":true,"width":-3}]"#,
        )
        .unwrap();
        assert_eq!(read.columns.len(), 2);
        assert_eq!(read.columns[0].width, Some(COLUMN_MAX));
        assert!(!read.columns[1].hidden);
        assert_eq!(read.columns[1].width, Some(COLUMN_MIN));
    }

    #[test]
    fn a_pattern_names_no_document() {
        covers!("FS-022");
        assert_eq!(pattern("users", false), "users");
        assert_eq!(pattern("users/ada/orders", false), "users/{}/orders");
        assert_eq!(pattern("users/ada/orders", true), "**/orders");
    }
}
