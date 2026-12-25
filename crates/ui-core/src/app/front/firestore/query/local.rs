//! The **local filter** (FS-053): conditions and a text search over the documents that are
//! loaded. It sends nothing, and what the server would answer may differ.

use std::rc::Rc;

use firecraft_engine::commands::view_state::MAX_VIEW_BYTES;
use firecraft_i18n::tr;
use firecraft_model::firestore::query::{
    Condition, Filter, GroupOperator, Operand, Parameter, Query, Target, WhenEmpty, filter_matches,
    is_document_name, read_query, write_query,
};
use firecraft_model::firestore::{
    DatabaseName, Document, DocumentPath, Edition, FieldPath, Kind, Value,
};
use firecraft_model::json::{Limits, Style, Value as Json, read, write};

use super::Builder;
use super::check::collection_at;
use crate::app::front::firestore::spot::Spot;
use crate::data_views::find::matches;
use crate::data_views::layout::ColumnKey;
use crate::data_views::rows::DataRow;
use crate::data_views::settings::DisplaySettings;
use crate::data_views::value::{ShowContext, display_text, inert};
use crate::dates::SystemTime;
use crate::tokens::data::LAYOUT_JSON_DEPTH;
use crate::wire;

/// How values are shown, whose texts the search reads.
struct Shown {
    settings: DisplaySettings,
    system: SystemTime,
    edition: Edition,
}

/// See the module documentation.
#[derive(Clone)]
pub struct LocalFilter {
    /// Its controls are unfolded.
    pub open: bool,
    text: String,
    pub(super) builder: Builder,
    shown: Option<Rc<Shown>>,
}

/// Counts only (SEC-091).
impl std::fmt::Debug for LocalFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("local_filter"))
            .field(wire!("open"), &self.open)
            .field(wire!("text"), &self.text.len())
            .field(wire!("builder"), &self.builder)
            .finish_non_exhaustive()
    }
}

/// The local filter as it is written now, over one row after another.
pub(in crate::app::front::firestore) struct Passing<'a> {
    text: &'a str,
    filter: Option<Filter>,
    /// The database whose documents the conditions name.
    named: &'a DatabaseName,
    context: ShowContext<'a>,
}

impl Passing<'_> {
    /// Whether `row` passes. `spot` says where its document is.
    pub(in crate::app::front::firestore) fn lets(
        &self,
        row: &DataRow,
        spot: impl FnOnce() -> Spot,
    ) -> bool {
        self.says(row) && self.meets(row, spot)
    }

    fn says(&self, row: &DataRow) -> bool {
        let holds = |text: &str| matches(text, self.text, false);
        let mut values = row.fields.iter().map(|(_, value)| value);
        self.text.is_empty()
            || holds(&row.id)
            || values.any(|value| holds(&display_text(Some(value), &self.context)))
    }

    fn meets(&self, row: &DataRow, spot: impl FnOnce() -> Spot) -> bool {
        let Some(filter) = &self.filter else {
            return true;
        };
        let spot = spot();
        let Some(Ok(path)) = spot.path().map(DocumentPath::parse) else {
            return false;
        };
        let document = Document {
            path,
            fields: row.fields.clone(),
            create_time: None,
            update_time: None,
        };
        filter_matches(filter, &document, self.named)
    }
}

impl LocalFilter {
    pub(in crate::app::front::firestore) fn new(spot: Spot, this: DatabaseName) -> Self {
        Self {
            open: false,
            text: String::new(),
            builder: Builder::local(spot, this),
            shown: None,
        }
    }

    /// The text that is searched for.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_text(&mut self, text: &str) {
        text.clone_into(&mut self.text);
    }

    /// Its conditions, written as those of a query are.
    #[must_use]
    pub const fn conditions(&self) -> &Builder {
        &self.builder
    }

    pub const fn conditions_mut(&mut self) -> &mut Builder {
        &mut self.builder
    }

    /// Shows every loaded document again.
    pub fn clear(&mut self) {
        self.text.clear();
        self.builder.clear();
    }

    /// Nothing is written in it.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.builder.form().is_plain()
    }

    pub(in crate::app::front::firestore) fn show_as(
        &mut self,
        settings: DisplaySettings,
        system: SystemTime,
        edition: Edition,
    ) {
        self.shown = Some(Rc::new(Shown {
            settings,
            system,
            edition,
        }));
    }

    /// The fields that conditions are on and that are not among `asked`, so that no row can meet
    /// those conditions.
    pub(in crate::app::front::firestore) fn misses(
        &self,
        asked: Option<&[FieldPath]>,
    ) -> Vec<String> {
        let Some(asked) = asked else {
            return Vec::new();
        };
        let mut missed = Vec::new();
        for condition in self.builder.form().conditions() {
            let Ok(path) = FieldPath::parse(condition.field.trim()) else {
                continue;
            };
            // A part of a map that was asked for makes the map itself be there too, but not whole:
            // it cannot be compared.
            let compared = condition.operator.takes_value();
            let there = asked.iter().any(|it| {
                let (asked, wanted) = (it.segments(), path.segments());
                wanted.starts_with(asked) || (!compared && asked.starts_with(wanted))
            });
            let name = inert(&path.format()).0;
            if !there && !condition.is_on_id() && !missed.contains(&name) {
                missed.push(name);
            }
        }
        missed
    }

    /// Adds a condition on the column `key`, whose values are of `kind`, for the user to fill in
    /// (UX-205).
    pub fn add_condition(&mut self, key: &ColumnKey, kind: Option<Kind>) {
        self.builder.add_condition(key, kind);
        self.open = true;
    }

    fn filter(&self) -> Option<Filter> {
        let edition = self.shown.as_ref()?.edition;
        self.builder.checked(edition).query.as_ref()?.filter.clone()
    }

    /// Whether a condition is not whole yet, so that none is applied.
    #[must_use]
    pub fn is_unfinished(&self) -> bool {
        let shown = self.shown.as_ref();
        shown.is_some_and(|it| self.builder.checked(it.edition).query.is_none())
    }

    /// What tells which rows, of documents of `this`, pass; none when nothing is filtered.
    pub(in crate::app::front::firestore) fn passing<'a>(
        &'a self,
        this: &'a DatabaseName,
    ) -> Option<Passing<'a>> {
        let shown = self.shown.as_ref()?;
        let filter = self.filter();
        if filter.is_none() && self.text.is_empty() {
            return None;
        }
        Some(Passing {
            text: &self.text,
            filter,
            named: self.builder.this(),
            context: ShowContext {
                settings: &shown.settings,
                this,
                system: Some(&shown.system),
            },
        })
    }

    /// The filter as a saved view keeps it (UX-213): its structure without a value, and apart from
    /// that the values, when it has any. None when nothing is written; none inside when it is not
    /// finished.
    #[allow(clippy::option_option, reason = "nothing to keep is not a refusal")]
    pub(in crate::app::front::firestore) fn taken_apart(
        &self,
        edition: Edition,
    ) -> Option<Option<(String, Option<String>)>> {
        if self.is_empty() {
            return None;
        }
        let checked = self.builder.checked(edition);
        Some(checked.query.as_ref().map(|query| {
            let mut shape = query.filter.clone();
            let mut compares = false;
            if let Some(filter) = &mut shape {
                compares = without_values(filter);
            }
            let searched = !self.text.is_empty();
            let text = Json::Bool(searched);
            let shape = written(shape, text);
            let kept = (searched || compares).then(|| {
                let mut filter = query.filter.clone();
                if let Some(filter) = &mut filter {
                    // Under another parent the same ID is meant, and not that document.
                    renamed(filter, self.builder.spot().path(), Some(ANYWHERE));
                }
                written(filter, Json::String(self.text.clone()))
            });
            (shape, kept)
        }))
    }

    /// Writes what [`LocalFilter::taken_apart`] gave in an empty filter. Without its values the
    /// conditions wait to be filled in, and none is applied. What is not of that form is no filter.
    pub(in crate::app::front::firestore) fn put_together(
        &mut self,
        shape: &str,
        values: Option<&str>,
    ) -> Together {
        let Some((mut filter, text)) = kept_filter(shape) else {
            return Together::Withheld;
        };
        let bare = text != Json::Bool(true) && !filter.as_mut().is_some_and(without_values);
        let mut together = if bare {
            Together::Whole
        } else {
            Together::Withheld
        };
        if let Some((with_values, Json::String(text))) = values.and_then(kept_filter) {
            self.text = text;
            filter = with_values;
            together = Together::Whole;
            if let Some(filter) = &mut filter
                && !renamed(filter, Some(ANYWHERE), self.builder.spot().path())
            {
                together = Together::OtherDocuments;
            }
        }
        let whole = together == Together::Whole;
        if let Some(filter) = filter
            && let Some(target) = collection_at(self.builder.spot())
        {
            self.builder.put(&Query {
                filter: Some(filter),
                ..Query::new(target)
            });
            if !whole {
                self.builder.change(super::form::Form::blank_values);
            }
        }
        together
    }

    /// `query` with the conditions added, for the server to answer; or why it cannot be asked.
    pub(in crate::app::front::firestore) fn added_to(
        &self,
        query: Option<&Query>,
    ) -> Result<Query, String> {
        if !self.text.is_empty() {
            return Err(tr!(
                "The server cannot search for a text. Clear the text first."
            ));
        }
        if self.is_unfinished() {
            return Err(tr!("Finish the parts that are marked first."));
        }
        let Some(filter) = self.filter() else {
            return Err(tr!("Add a condition first."));
        };
        let Some(query) = query else {
            return Err(tr!("The query itself cannot be run as it is written."));
        };
        let of = |filter: Filter| match filter {
            Filter::Group {
                op: GroupOperator::And,
                filters,
            } => filters,
            other => vec![other],
        };
        let mut filters = query.filter.clone().map(of).unwrap_or_default();
        filters.extend(of(filter));
        let mut query = query.clone();
        query.filter = Some(if filters.len() == 1 {
            filters.remove(0)
        } else {
            Filter::Group {
                op: GroupOperator::And,
                filters,
            }
        });
        Ok(query)
    }
}

/// How a filter came back from a saved view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::front::firestore) enum Together {
    Whole,
    /// Its values were saved with another connection or database, or cannot be read.
    Withheld,
    /// It compares with documents of another collection than the one it is applied to.
    OtherDocuments,
}

/// Has the conditions on the document's name that compare with a document of the collection `from`
/// compare with that of the same ID in `to`. Whether none is left that compares with a document of
/// another collection; the whole paths of a collection group are such, and right there.
fn renamed(filter: &mut Filter, from: Option<&str>, to: Option<&str>) -> bool {
    let own = |value: &mut Value| {
        let Value::Reference(reference) = value else {
            return true;
        };
        let path = reference.path.format();
        let Some((parent, id)) = path.rsplit_once('/') else {
            return false;
        };
        if Some(parent) == to {
            return true;
        }
        let there = (Some(parent) == from).then(|| to.map(|to| format!("{to}/{id}")));
        let there = there.flatten().and_then(|it| DocumentPath::parse(&it).ok());
        let is_own = there.is_some();
        if let Some(there) = there {
            reference.path = there;
        }
        is_own
    };
    match filter {
        Filter::Group { filters, .. } => {
            let all = filters.iter_mut().map(|filter| renamed(filter, from, to));
            all.fold(true, |all, own| all & own)
        }
        Filter::Condition(Condition::Field { field, operand, .. }) if is_document_name(field) => {
            match operand {
                Operand::Value(Value::Array(items)) => {
                    items.iter_mut().map(own).fold(true, |all, own| all & own)
                }
                Operand::Value(value) => own(value),
                Operand::Parameter(_) => true,
            }
        }
        Filter::Condition(_) => true,
    }
}

/// Takes every value out of `filter`. Whether there was one.
fn without_values(filter: &mut Filter) -> bool {
    match filter {
        Filter::Group { filters, .. } => {
            let had = filters.iter_mut().map(without_values);
            // Of each one, not only of the first that has any.
            had.fold(false, |any, had| any | had)
        }
        Filter::Condition(Condition::Field { operand, .. }) => {
            *operand = Operand::Parameter(wire!("value").to_owned());
            true
        }
        Filter::Condition(Condition::Unary { .. }) => false,
    }
}

/// A filter with what is kept of its text, as a saved view keeps them: a query of no collection
/// in particular, since the view is for every one of its pattern.
fn written(filter: Option<Filter>, text: Json) -> String {
    let mut members = vec![(wire!("text").to_owned(), text)];
    if filter.is_some() {
        let query = Query {
            filter,
            parameters: vec![Parameter {
                name: wire!("value").to_owned(),
                kind: Kind::String,
                when_empty: WhenEmpty::Error,
            }],
            ..Query::new(anywhere())
        };
        let query = Json::String(write_query(&query, Style::Compact));
        members.push((wire!("query").to_owned(), query));
    }
    write(&Json::Object(members), Style::Compact)
}

/// The collection that a kept filter is written for: a document that it names in there is that
/// with the same ID in the collection the filter is applied to.
const ANYWHERE: &str = wire!("filter");

fn anywhere() -> Target {
    Target {
        parent: Vec::new(),
        collection_id: ANYWHERE.to_owned(),
        all_descendants: false,
    }
}

/// Reads what [`written`] wrote, which is held to the bound of a saved view.
fn kept_filter(text: &str) -> Option<(Option<Filter>, Json)> {
    let limits = Limits {
        max_bytes: MAX_VIEW_BYTES,
        max_depth: LAYOUT_JSON_DEPTH,
    };
    let kept = read(text.as_bytes(), limits).ok()?;
    let filter = match kept.get(wire!("query")) {
        None => None,
        Some(query) => read_query(query.as_str()?.as_bytes()).ok()?.filter,
    };
    Some((filter, kept.get(wire!("text"))?.clone()))
}
