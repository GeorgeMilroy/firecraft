//! The **local filter** (FS-053): conditions and a text search over the documents that are
//! loaded. It sends nothing, and what the server would answer may differ.

use std::rc::Rc;

use firecraft_engine::commands::view_state::MAX_VIEW_BYTES;
use firecraft_i18n::tr;
use firecraft_model::firestore::query::{
    Condition, Filter, GroupOperator, Operand, Parameter, Query, Target, WhenEmpty, filter_matches,
    read_query, write_query,
};
use firecraft_model::firestore::{DatabaseName, Document, DocumentPath, Edition, Kind};
use firecraft_model::json::{Limits, Style, Value as Json, read, write};

use super::Builder;
use super::check::collection_at;
use crate::app::front::firestore::spot::Spot;
use crate::data_views::find::matches;
use crate::data_views::rows::DataRow;
use crate::data_views::settings::DisplaySettings;
use crate::data_views::value::{ShowContext, display_text};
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
        filter_matches(filter, &document, self.context.this)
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

    /// What tells which rows pass; none when nothing is filtered.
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
            let kept = (searched || compares)
                .then(|| written(query.filter.clone(), Json::String(self.text.clone())));
            (shape, kept)
        }))
    }

    /// Writes what [`LocalFilter::taken_apart`] gave in an empty filter. Whether every value is
    /// there: without them the conditions wait to be filled in, and none is applied. What is not
    /// of that form is no filter.
    pub(in crate::app::front::firestore) fn put_together(
        &mut self,
        shape: &str,
        values: Option<&str>,
    ) -> bool {
        let Some((mut filter, text)) = kept_filter(shape) else {
            return false;
        };
        let mut whole = text != Json::Bool(true) && !filter.as_mut().is_some_and(without_values);
        if let Some((with_values, Json::String(text))) = values.and_then(kept_filter) {
            self.text = text;
            filter = with_values;
            whole = true;
        }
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
        whole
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

fn anywhere() -> Target {
    Target {
        parent: Vec::new(),
        collection_id: wire!("filter").to_owned(),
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
