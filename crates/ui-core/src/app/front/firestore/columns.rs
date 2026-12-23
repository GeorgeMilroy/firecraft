//! The layout of the columns of a table, remembered for each resource pattern and shared by every
//! connection and database (UX-101). Every tab of a pattern shows the same layout: a change made
//! in one is taken over by the others.

use std::collections::{HashMap, HashSet};

use firecraft_engine::commands::data_views::{
    GetLayout, GetLayoutOutput, GetLayoutParams, Layout, SaveLayout, SaveLayoutOutput,
    SaveLayoutParams,
};
use firecraft_engine::commands::view_state::{MAX_VIEW_BYTES, Service};
use firecraft_i18n::tr;
use firecraft_model::firestore::FieldPath;
use firecraft_model::json::{Limits, Number, Style, Value, read, write};

use super::running::{Reader, Running};
use crate::app::view::{ErrorReport, report};
use crate::data_views::layout::{ColumnKey, ColumnLayout, LayoutColumn};
use crate::tokens::data::{COLUMN_MAX, COLUMN_MIN, LAYOUT_JSON_DEPTH};
use crate::wire;

/// What the user does to the columns of a table. The names in it are the project's; its `Debug`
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
    /// Every column is shown again, as a table shows them that nobody arranged.
    Reset,
}

/// Widths come from the pointer and from what was read, and are numbers both times.
impl Eq for Arrange {}

/// What is remembered for one pattern.
#[derive(Default)]
struct Remembered {
    /// Counts what tabs are to take over.
    version: u64,
    layout: Option<ColumnLayout>,
    /// The preview kept in the same record, which saving the columns must not lose.
    preview: String,
    /// It was read once.
    read: bool,
    reading: Option<Running<GetLayoutOutput>>,
    saving: Option<Running<SaveLayoutOutput>>,
    /// The user changed it since it was last sent.
    unsaved: bool,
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

    /// Takes over a layout that the user made, to be remembered. Its version.
    pub(super) fn put(&mut self, pattern: &str, layout: ColumnLayout) -> u64 {
        let version = self.next();
        let of = self.of.entry(pattern.to_owned()).or_default();
        of.version = version;
        of.layout = Some(layout);
        of.unsaved = true;
        version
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
                        let columns = layout.as_ref().and_then(|it| from_json(&it.columns));
                        of.preview = layout.map_or_else(String::new, |it| it.preview);
                        // What the user did meanwhile is newer.
                        if of.version == 0 {
                            of.layout = columns;
                            self.versions = self.versions.wrapping_add(1);
                            of.version = self.versions;
                        }
                    }
                    // Saving over what could not be read would lose the preview beside it.
                    Err(error) if of.unsaved => {
                        of.unsaved = false;
                        failed.push(not_remembered(&error));
                    }
                    Err(_) => {}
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
                of.saving = Some(engine.call::<SaveLayout>(SaveLayoutParams {
                    service: Service::Firestore,
                    pattern: pattern.clone(),
                    layout: Layout {
                        columns: to_json(layout),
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
    let what = tr!("The layout of the columns is not remembered: it holds until the tab closes.");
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

/// The layout as it is kept: the columns in their order, each with what is not as usual.
fn to_json(layout: &ColumnLayout) -> String {
    let flag = |name: &str, on: bool| on.then(|| (name.to_owned(), Value::Bool(true)));
    let columns = layout.columns.iter().map(|column| {
        let key = match &column.key {
            ColumnKey::Id => (wire!("id").to_owned(), Value::Bool(true)),
            ColumnKey::Field(path) => (wire!("field").to_owned(), Value::String(path.format())),
            ColumnKey::Metadata(key) => (wire!("metadata").to_owned(), Value::String(key.clone())),
        };
        let width = column.width.and_then(|width| {
            let number = Number::from_f64(f64::from(width.round()))?;
            Some((wire!("width").to_owned(), Value::Number(number)))
        });
        let mut members = vec![key];
        members.extend(width);
        members.extend(flag(wire!("hidden"), column.hidden));
        members.extend(flag(wire!("pinned"), column.pinned));
        members.extend(flag(wire!("split"), column.split));
        Value::Object(members)
    });
    write(&Value::Array(columns.collect()), Style::Compact)
}

/// Reads what [`to_json`] wrote. What is not of that form is no layout, and a column that cannot
/// be told is left out.
fn from_json(text: &str) -> Option<ColumnLayout> {
    let limits = Limits {
        max_bytes: MAX_VIEW_BYTES,
        max_depth: LAYOUT_JSON_DEPTH,
    };
    let kept = read(text.as_bytes(), limits).ok()?;
    let mut layout = ColumnLayout::default();
    let mut seen = HashSet::new();
    for column in kept.as_array()? {
        let text = |name: &str| column.get(name).and_then(Value::as_str);
        let flag = |name: &str| column.get(name).and_then(Value::as_bool) == Some(true);
        let key = if flag(wire!("id")) {
            ColumnKey::Id
        } else if let Some(path) = text(wire!("field")) {
            let Ok(path) = FieldPath::parse(path) else {
                continue;
            };
            ColumnKey::Field(path)
        } else if let Some(key) = text(wire!("metadata")) {
            ColumnKey::Metadata(key.to_owned())
        } else {
            continue;
        };
        if !seen.insert(key.clone()) {
            continue;
        }
        let width = column.get(wire!("width")).and_then(Value::as_number);
        let width = width.and_then(Number::as_f64);
        #[allow(
            clippy::cast_possible_truncation,
            reason = "held between two small numbers"
        )]
        let width = width.map(|width| {
            let most = f64::from(COLUMN_MAX);
            width.clamp(f64::from(COLUMN_MIN), most) as f32
        });
        layout.columns.push(LayoutColumn {
            // The ID is always there to tell the documents apart.
            hidden: flag(wire!("hidden")) && key != ColumnKey::Id,
            width,
            pinned: flag(wire!("pinned")),
            split: flag(wire!("split")),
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
        let text = to_json(&layout);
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
