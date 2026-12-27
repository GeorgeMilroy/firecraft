//! The versions of a document: the one that was read, the one there is now, and what the user
//! typed, put together field by field (FS-088).

use firecraft_model::firestore::query::{Answers, Query, query_finds, resolve};
use firecraft_model::firestore::{
    DatabaseName, Document, DocumentPath, FieldPath, Map, Timestamp, Value,
};
use firecraft_model::json::Style;
use firecraft_model::json::{Value as Json, write};
use firecraft_model::typed_json::{HashRule, write_document};

use super::query::index::{member, part_of};
use super::rows;
use crate::data_views::diff::{diff_fields, update_mask};
use crate::data_views::rows::{DataRow, Mark, MetaValue};
use crate::wire;

/// A document as it was at one time.
#[derive(Clone, PartialEq)]
pub struct Version {
    pub fields: Map,
    pub created: Option<Timestamp>,
    pub updated: Timestamp,
}

/// The fields are the project's data (SEC-091).
impl std::fmt::Debug for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("version"))
            .field(wire!("fields"), &self.fields.len())
            .finish_non_exhaustive()
    }
}

impl Version {
    pub(super) fn of(document: Document) -> Option<(DocumentPath, Self)> {
        let version = Self {
            fields: document.fields,
            created: document.create_time,
            updated: document.update_time?,
        };
        Some((document.path, version))
    }

    /// The version that `row` holds, as [`rows::row`] makes it.
    pub(super) fn of_row(row: &DataRow) -> Option<Self> {
        let time = |at: usize| match row.metadata.get(at) {
            Some(Some(MetaValue::Value(Value::Timestamp(time)))) => Some(*time),
            _ => None,
        };
        Some(Self {
            fields: row.fields.clone(),
            created: time(0),
            updated: time(1)?,
        })
    }

    /// The row of this version among those that a query brought, or that a listing did.
    pub(super) fn row(
        &self,
        path: &DocumentPath,
        whole_path: bool,
        asks: Option<&Asks>,
        this: Option<&DatabaseName>,
    ) -> DataRow {
        let document = self.document(path);
        let judged = asks.and_then(|asks| asks.answered.as_ref()).zip(this);
        let finds = judged.is_none_or(|(query, this)| query_finds(query, &document, this));
        let mut row = rows::row(document, whole_path, None);
        if let Some(fields) = asks.and_then(|asks| asks.fields.as_deref()) {
            row.fields = only(&row.fields, fields);
            rows::in_part(&mut row);
        }
        row.mark = (!finds).then_some(Mark::Unmatched);
        row
    }

    pub(super) fn document(&self, path: &DocumentPath) -> Document {
        Document {
            path: path.clone(),
            fields: self.fields.clone(),
            create_time: self.created,
            update_time: Some(self.updated),
        }
    }

    /// The whole document at `path` as the engine takes it back.
    pub(super) fn text(&self, path: &DocumentPath, this: &DatabaseName) -> String {
        write_document(&self.document(path), this, Style::Compact)
    }
}

/// What a query asks of a document, by which one that changed is shown among its rows.
pub(super) struct Asks {
    /// With its parameters answered; none when it could not be, so that nothing is judged by it.
    answered: Option<Query>,
    /// The fields that it asks for, when it asks for some (FS-045).
    fields: Option<Vec<FieldPath>>,
}

impl Asks {
    pub(super) fn of(query: &Query, answers: &Answers) -> Self {
        Self {
            answered: resolve(query, answers).ok(),
            fields: query.projected_fields().map(<[FieldPath]>::to_vec),
        }
    }
}

/// A document that is not in the version a change was made on.
#[derive(Clone, PartialEq)]
pub struct Both {
    /// Its path in the database.
    pub path: String,
    /// The version the change was made on, when it is known.
    pub before: Option<Version>,
    /// The version there is now; none when there is no document.
    pub now: Option<Version>,
    /// Why undoing cannot put it back, whatever the user decides.
    pub fixed: Option<Fixed>,
    /// When there was none, where there is none `now`, as far as that is known.
    pub gone: Option<Timestamp>,
    /// How what the user decided stands to the version there is now.
    pub decision: Decision,
    /// Others changed it since, so that undoing needs a decision. When none did, the same undo
    /// can be tried again.
    pub changed: bool,
}

/// Why a document cannot be put back (JOB-133).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixed {
    /// A field that the change wrote is inside a value now that holds no fields.
    NoMap,
    /// It is not known which fields the change wrote.
    FieldsUnknown,
    /// A reason that this version does not know.
    Other,
}

/// See [`Both::decision`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Decision {
    #[default]
    None,
    /// It was made on a version that is not there any more.
    Stale,
    Current,
}

impl std::fmt::Debug for Both {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("both"))
            .field(wire!("before"), &self.before)
            .field(wire!("now"), &self.now)
            .finish_non_exhaustive()
    }
}

/// What a partial result of a change says.
pub(super) enum Said {
    /// Both versions of each document that is another one now.
    Differing(Vec<Both>),
    /// The fields that break a rule, by their paths.
    Refused(Vec<String>),
}

fn text<'a>(json: &'a Json, name: &str) -> Option<&'a str> {
    match member(json, name)? {
        Json::String(text) => Some(text),
        _ => None,
    }
}

/// Reads `part`, a partial result of a change to the database `this`.
pub(super) fn said_in(part: &str, this: &DatabaseName) -> Option<Said> {
    let json = part_of(part)?;
    if let Some(Json::Array(versions)) = member(&json, wire!("versions")) {
        let version = |json: &Json, name: &str| {
            let json = member(json, name).filter(|json| !matches!(json, Json::Null))?;
            let document = rows::document(&write(json, Style::Compact), this)?;
            Version::of(document).map(|(_, version)| version)
        };
        let gone = text(&json, wire!("gone_at"));
        let gone = gone.and_then(|at| Timestamp::parse_rfc3339(at).ok());
        let all = versions.iter().filter_map(|json| {
            let now = version(json, wire!("now"));
            Some(Both {
                path: text(json, wire!("path"))?.to_owned(),
                before: version(json, wire!("before")),
                gone: gone.filter(|_| now.is_none()),
                now,
                fixed: member(json, wire!("not_restorable")).and_then(|why| match why {
                    Json::Null => None,
                    Json::String(why) if why == wire!("parent_not_a_map") => Some(Fixed::NoMap),
                    Json::String(why) if why == wire!("fields_not_recorded") => {
                        Some(Fixed::FieldsUnknown)
                    }
                    _ => Some(Fixed::Other),
                }),
                changed: !matches!(
                    text(json, wire!("state")),
                    Some(it) if it == wire!("as_left") || it == wire!("as_before")
                ),
                decision: match text(json, wire!("decision")) {
                    Some(it) if it == wire!("current") => Decision::Current,
                    Some(it) if it == wire!("stale") => Decision::Stale,
                    _ => Decision::None,
                },
            })
        });
        return Some(Said::Differing(all.collect()));
    }
    let Some(Json::Array(violations)) = member(&json, wire!("violations")) else {
        return None;
    };
    let fields = violations.iter();
    let fields = fields.filter_map(|json| text(json, wire!("field")).map(str::to_owned));
    Some(Said::Refused(fields.collect()))
}

/// Which of two versions a field is taken from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Mine,
    Theirs,
}

/// A field that the user changed, beside what became of it meanwhile.
#[derive(Clone, PartialEq)]
pub struct Side {
    pub path: FieldPath,
    /// As it was read; none when it was not there.
    pub before: Option<Value>,
    pub mine: Option<Value>,
    pub theirs: Option<Value>,
    /// Both sides changed it, and not to the same as the server keeps it (JOB-262).
    pub both: bool,
    /// The user's choice for one that both changed.
    pub pick: Option<Pick>,
}

pub(super) fn value_at<'a>(map: &'a Map, path: &FieldPath) -> Option<&'a Value> {
    let (last, parents) = path.segments().split_last()?;
    let mut map = map;
    for name in parents {
        match map.get(name)? {
            Value::Map(inner) => map = inner,
            _ => return None,
        }
    }
    map.get(last)
}

/// Sets the value at `path`, making the maps above it, or removes it.
pub(super) fn set_at(map: &mut Map, path: &[String], value: Option<Value>) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        match value {
            Some(value) => _ = map.insert(first.clone(), value),
            None => _ = map.remove(first),
        }
        return;
    }
    if !matches!(map.get(first), Some(Value::Map(_))) {
        if value.is_none() {
            return;
        }
        map.insert(first.clone(), Value::Map(Map::new()));
    }
    if let Some(Value::Map(inner)) = map.get_mut(first) {
        set_at(inner, rest, value);
    }
}

/// What of `map` lies at `paths`, and nothing else.
pub(super) fn only(map: &Map, paths: &[FieldPath]) -> Map {
    let mut fields = Map::new();
    for path in paths {
        set_at(&mut fields, path.segments(), value_at(map, path).cloned());
    }
    fields
}

/// Whether a change of one of the paths touches the other.
fn overlap(a: &FieldPath, b: &FieldPath) -> bool {
    let (a, b) = (a.segments(), b.segments());
    a.iter().zip(b).all(|(a, b)| a == b)
}

/// The fields that `mine` changed of `opened`, each beside what it is in `now`.
pub(super) fn sides(opened: &Map, mine: &Map, now: &Map) -> Vec<Side> {
    let theirs = update_mask(&diff_fields(Some(opened), Some(now)).changes);
    let changed = update_mask(&diff_fields(Some(opened), Some(mine)).changes);
    let sides = changed.into_iter().map(|path| {
        let (mine, now) = (value_at(mine, &path), value_at(now, &path));
        let same = HashRule::CURRENT.same_value(mine, now);
        let both = !same && theirs.iter().any(|other| overlap(&path, other));
        Side {
            before: value_at(opened, &path).cloned(),
            mine: mine.cloned(),
            theirs: now.cloned(),
            both,
            pick: None,
            path,
        }
    });
    sides.collect()
}

/// `now` with the user's changes; none while a field that both changed waits for a choice.
pub(super) fn merged(now: &Map, sides: &[Side]) -> Option<Map> {
    let mut fields = now.clone();
    for side in sides {
        match (side.both, side.pick) {
            (true, None) => return None,
            (true, Some(Pick::Theirs)) => {}
            _ => set_at(&mut fields, side.path.segments(), side.mine.clone()),
        }
    }
    Some(fields)
}
