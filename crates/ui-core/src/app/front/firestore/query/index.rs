//! **Index this query may need** (FS-051): what the engine derives from a query that the server
//! refused, in words, beside what the server said.

use firecraft_engine::commands::firestore_queries::FailureView;
use firecraft_engine::firestore::index::{IndexMode, IndexNeeded, IndexScope};
use firecraft_i18n::tr;
use firecraft_model::json::{Limits, Value as Json, read};

use crate::app::front::links::link_in;
use crate::data_views::value::inert;
use crate::wire;

/// See the module documentation.
#[derive(Clone, PartialEq, Eq)]
pub struct Index {
    /// The collection, or the collections, it is of.
    pub place: String,
    /// Its fields in order, each with how it is indexed.
    pub fields: Vec<(String, String)>,
}

/// The names of collections and fields are the project's data (SEC-091).
impl std::fmt::Debug for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("index"))
            .field(wire!("fields"), &self.fields.len())
            .finish_non_exhaustive()
    }
}

impl Index {
    fn new(collection: &str, group: bool, fields: Vec<(String, String)>) -> Self {
        Self {
            place: if group {
                tr!("Collection group {id}", id = collection)
            } else {
                tr!("Collection {id}", id = collection)
            },
            fields,
        }
    }

    /// The list as it is copied.
    #[must_use]
    pub fn text(&self) -> String {
        let fields = self.fields.iter();
        let mut lines = vec![self.place.clone()];
        lines
            .extend(fields.map(|(field, mode)| tr!("{field}: {mode}", field = field, mode = mode)));
        lines.join("\n")
    }
}

fn mode_name(mode: IndexMode) -> String {
    match mode {
        IndexMode::Ascending => tr!("ascending"),
        IndexMode::Descending => tr!("descending"),
        IndexMode::ArrayContains => tr!("array"),
    }
}

impl From<&IndexNeeded> for Index {
    fn from(needed: &IndexNeeded) -> Self {
        let fields = needed.fields.iter();
        let fields = fields
            .map(|field| (inert(&field.field).0, mode_name(field.mode)))
            .collect();
        let group = needed.scope == IndexScope::CollectionGroup;
        Self::new(&inert(&needed.collection_id).0, group, fields)
    }
}

/// What came with a refusal.
#[derive(Clone, Default, PartialEq, Eq)]
pub(in crate::app::front::firestore) struct Refusal {
    /// What the server said, cleaned.
    pub said: Option<String>,
    /// The web address in the whole of it, of which `said` may be a part only, or why that is not
    /// opened.
    pub link: Option<Result<String, String>>,
    pub index: Option<Index>,
}

fn address_in(said: &str) -> Option<Result<String, String>> {
    link_in(said).map(|link| link.map(str::to_owned))
}

impl Refusal {
    /// What came with the refusal `error`.
    pub fn of(error: &FailureView) -> Self {
        let message = error.message.as_ref();
        Self {
            said: message.map(|message| message.shown.clone()),
            link: message.and_then(|message| address_in(&message.details)),
            index: error.index.as_ref().map(Index::from),
        }
    }
}

pub(in crate::app::front::firestore) fn member<'a>(json: &'a Json, name: &str) -> Option<&'a Json> {
    let mut members = json.as_object()?.iter();
    members
        .find(|(key, _)| key.as_str() == name)
        .map(|(_, value)| value)
}

pub(in crate::app::front::firestore) fn text<'a>(json: &'a Json, name: &str) -> Option<&'a str> {
    match member(json, name)? {
        Json::String(text) => Some(text),
        _ => None,
    }
}

/// The refusal in `part`, a partial result of a command, when it is one.
pub(in crate::app::front::firestore) fn refusal_in(part: &Json) -> Option<Refusal> {
    let refusal = member(part, wire!("refusal"))?;
    let message = |name| text(member(refusal, wire!("message"))?, name);
    let said = message(wire!("shown")).map(str::to_owned);
    let link = message(wire!("details")).and_then(address_in);
    let index = member(refusal, wire!("index")).and_then(|index| {
        let collection = text(index, wire!("collection_id"))?;
        let group = text(index, wire!("scope"))? == wire!("collection_group");
        let Json::Array(fields) = member(index, wire!("fields"))? else {
            return None;
        };
        let fields = fields.iter().map(|field| {
            let mode = text(field, wire!("mode"))?;
            let mode = [
                (wire!("ascending"), IndexMode::Ascending),
                (wire!("descending"), IndexMode::Descending),
                (wire!("array_contains"), IndexMode::ArrayContains),
            ]
            .into_iter()
            .find(|(name, _)| *name == mode)?;
            Some((inert(text(field, wire!("field"))?).0, mode_name(mode.1)))
        });
        Some(Index::new(
            &inert(collection).0,
            group,
            fields.collect::<Option<_>>()?,
        ))
    });
    Some(Refusal { said, link, index })
}

/// A partial result as JSON.
pub(in crate::app::front::firestore) fn part_of(text: &str) -> Option<Json> {
    let limits = Limits {
        max_bytes: usize::MAX,
        max_depth: firecraft_model::typed_json::MAX_JSON_DEPTH.saturating_add(1),
    };
    read(text.as_bytes(), limits).ok()
}
