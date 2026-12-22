//! The tab of a collection: its documents, read a page at a time as a query without a condition,
//! ordered by name (FS-006, FS-009, FS-011), and how the user looks at them. The documents live
//! here only, and go with the tab (FS-012, SEC-091).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use firecraft_engine::Invoker;
use firecraft_engine::commands::firestore::{
    DocumentsListOutput, DocumentsListParams, ListDocuments,
};
use firecraft_engine::commands::firestore_queries::{PageOutput, QueryParams, RunQuery};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::query::{Query, Target, write_query};
use firecraft_model::firestore::{DatabaseName, FieldPath, Kind, Map, Value};
use firecraft_model::json::Style;

use super::rows;
use super::running::{LargeRead, Running, Step};
use super::spot::Spot;
use super::words::{LIST_PERMISSION, refusal};
use crate::app::view::ErrorReport;
use crate::data_views::json_state::JsonViewState;
use crate::data_views::layout::{ColumnKey, Discovery};
use crate::data_views::rows::{DataRow, More, SortKey, sorted};
use crate::data_views::tree_nodes::NodePath;
use crate::tokens::data::{
    GEOPOINT_CHARACTERS, MEASURED_CHARACTERS, NUMBER_CHARACTERS, TIMESTAMP_CHARACTERS,
    WIDE_CHARACTERS,
};
use crate::wire;

/// How the documents are shown (FS-020).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DataView {
    #[default]
    Table,
    Tree,
    Json,
}

impl DataView {
    pub const ALL: [Self; 3] = [Self::Table, Self::Tree, Self::Json];

    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Table => tr!("Table"),
            Self::Tree => tr!("Tree"),
            Self::Json => tr!("JSON"),
        }
    }
}

/// How the user looks at the documents. Changing it reads nothing again.
#[derive(Clone, Debug, Default)]
pub struct Looks {
    pub view: DataView,
    /// The table in place of cards in the Compact class (UX-043).
    pub as_table: bool,
    /// The details panel is open.
    pub details: bool,
    /// The columns' widths that the user set, by the column's name in [`Column::name`].
    pub widths: HashMap<String, f32>,
    /// The open nodes of the tree.
    pub open: HashSet<NodePath>,
    pub json: JsonViewState,
}

/// A column of the table: the ID, or a field at the top of the documents (FS-022).
#[derive(Clone, PartialEq, Eq)]
pub struct Column {
    pub key: ColumnKey,
    /// The type of its values, when all the loaded ones share it. A null says that a value is
    /// missing, so it counts only when there is nothing else.
    pub kind: Option<Kind>,
    /// The most characters a value of the first page shows.
    pub characters: usize,
}

impl Column {
    /// Its name among the columns.
    #[must_use]
    pub fn name(&self) -> String {
        match &self.key {
            // No field path begins like this.
            ColumnKey::Id => String::from("/"),
            ColumnKey::Field(path) => path.format(),
            ColumnKey::Metadata(key) => format!("/{key}"),
        }
    }
}

enum Reading {
    Query(Running<PageOutput>),
    Listing(Running<DocumentsListOutput>),
}

/// See the module documentation.
pub struct Collection {
    spot: Spot,
    this: DatabaseName,
    pub looks: Looks,

    rows: Arc<Vec<DataRow>>,
    missing: Arc<BTreeSet<usize>>,
    discovery: Discovery,
    columns: Arc<Vec<Column>>,
    order: Arc<Vec<usize>>,
    sort: Vec<SortKey>,
    sort_notes: Vec<String>,
    /// Counts the changes of the rows and their order.
    revision: u64,

    /// Paths without documents are listed too (FS-008).
    show_missing: bool,
    /// The rows were read by a listing, not by a query (FS-011).
    by_listing: bool,

    selected: BTreeSet<usize>,
    current: Option<usize>,

    running: Option<Reading>,
    /// The documents of the page on its way.
    arriving: Vec<DataRow>,
    unread: usize,
    /// The page on its way starts the rows anew.
    anew: bool,
    /// How many pages the user asked for, and how many of them are there.
    wanted: usize,
    pages: usize,
    loaded: u64,
    next: Option<String>,
    more: More,
    read: bool,
    first_read_time: Option<String>,
    read_time: Option<String>,
    spans_two_times: bool,
    failed: Option<ErrorReport>,
    /// What the server said to a refusal, cleaned.
    said: Option<String>,
    asks: Option<LargeRead>,
    confirmed: Option<LargeRead>,
}

/// Counts only (SEC-091).
impl std::fmt::Debug for Collection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("collection"))
            .field(wire!("rows"), &self.rows.len())
            .field(wire!("more"), &self.more)
            .field(wire!("loading"), &self.running.is_some())
            .field(wire!("selected"), &self.selected.len())
            .finish_non_exhaustive()
    }
}

impl Collection {
    /// The first page of the collection at `spot`, asked for.
    pub(super) fn open(engine: &Invoker, spot: Spot, this: DatabaseName) -> Self {
        let mut collection = Self {
            spot,
            this,
            looks: Looks::default(),
            rows: Arc::default(),
            missing: Arc::default(),
            discovery: Discovery::default(),
            columns: Arc::default(),
            order: Arc::default(),
            sort: Vec::new(),
            sort_notes: Vec::new(),
            revision: 0,
            show_missing: false,
            by_listing: false,
            selected: BTreeSet::new(),
            current: None,
            running: None,
            arriving: Vec::new(),
            unread: 0,
            anew: true,
            wanted: 1,
            pages: 0,
            loaded: 0,
            next: None,
            more: More::None,
            read: false,
            first_read_time: None,
            read_time: None,
            spans_two_times: false,
            failed: None,
            said: None,
            asks: None,
            confirmed: None,
        };
        collection.send(engine);
        collection
    }

    // ----- reading ------------------------------------------------------------------------------

    /// Reads as many pages again as are there, from a new first one (FS-012). What is shown
    /// stays until it is there.
    pub(super) fn refresh(&mut self, engine: &Invoker) {
        self.wanted = self.pages.max(1);
        self.start_anew(engine);
    }

    fn start_anew(&mut self, engine: &Invoker) {
        self.anew = true;
        self.pages = 0;
        self.confirmed = None;
        self.send(engine);
    }

    /// Reads the next page, or the one that failed.
    pub(super) fn more(&mut self, engine: &Invoker) {
        if self.running.is_some() || !(self.anew || self.next.is_some()) {
            return;
        }
        self.wanted = self.wanted.max(self.pages.saturating_add(1));
        self.send(engine);
    }

    pub(super) fn stop(&mut self) {
        self.running = None;
        self.arriving.clear();
        self.wanted = self.pages.max(1);
        if !self.read {
            self.failed = Some(crate::app::view::said(tr!("Reading was stopped.")));
        }
    }

    pub(super) fn set_show_missing(&mut self, engine: &Invoker, show: bool) {
        if self.show_missing != show {
            self.show_missing = show;
            self.wanted = 1;
            self.start_anew(engine);
        }
    }

    pub(super) fn answer(&mut self, engine: &Invoker, go_on: bool) {
        let Some(asks) = self.asks.take() else {
            return;
        };
        if go_on {
            self.confirmed = Some(asks);
            self.send(engine);
        } else {
            self.wanted = self.pages.max(1);
        }
    }

    fn send(&mut self, engine: &Invoker) {
        self.failed = None;
        self.said = None;
        self.asks = None;
        self.arriving.clear();
        self.unread = 0;
        let connection = self.spot.connection.clone();
        let database = Some(self.spot.database.clone());
        let path = self.spot.path().unwrap_or_default();
        let (loaded, next) = if self.anew {
            (0, None)
        } else {
            (self.loaded, self.next.clone())
        };
        let given: Vec<String> = self.confirmed.iter().map(|read| read.text()).collect();
        self.running = if self.show_missing {
            let params = DocumentsListParams {
                connection,
                database,
                collection: path.to_owned(),
                page_size: None,
                page_token: next,
                show_missing: true,
                loaded,
            };
            Some(Reading::Listing(Running::new(
                engine.call_confirming::<ListDocuments>(params, given),
            )))
        } else {
            Target::collection(path).map(|target| {
                let query = write_query(&Query::new(target), Style::Compact);
                let params = QueryParams {
                    connection,
                    database,
                    query: query.into(),
                    answers: Default::default(),
                    place: Default::default(),
                    page_size: None,
                    loaded,
                    read_time: self.first_read_time.clone().filter(|_| next.is_some()),
                    after: next,
                    record_history: false,
                };
                Reading::Query(Running::new(
                    engine.call_confirming::<RunQuery>(params, given),
                ))
            })
        };
    }

    /// Takes in what arrived. Whether a page was read, once, when one ended.
    pub(super) fn follow(&mut self, engine: &Invoker) -> Option<bool> {
        let read = match self.running.as_mut()? {
            Reading::Query(_) => self.follow_query()?,
            Reading::Listing(running) => {
                let result = running.ended()?;
                self.running = None;
                self.take_listing(result)
            }
        };
        if read && self.pages < self.wanted && self.next.is_some() {
            self.send(engine);
        } else if read {
            self.wanted = self.pages;
        }
        Some(read)
    }

    fn follow_query(&mut self) -> Option<bool> {
        loop {
            let Some(Reading::Query(running)) = &mut self.running else {
                return None;
            };
            match running.step()? {
                Step::Part(part) => self.take_part(&part),
                Step::Ended(result) => {
                    self.running = None;
                    return Some(self.take_page(result));
                }
            }
        }
    }

    /// A part of a page: `{"document": …}`, or what the server said to a refusal.
    fn take_part(&mut self, part: &str) {
        use firecraft_model::json::{Limits, Value as Json, read, write};
        let limits = Limits {
            max_bytes: usize::MAX,
            max_depth: firecraft_model::typed_json::MAX_JSON_DEPTH.saturating_add(1),
        };
        let member = |json: &Json, name: &str| match json {
            Json::Object(members) => members
                .iter()
                .find(|(key, _)| key.as_str() == name)
                .map(|(_, value)| value.clone()),
            _ => None,
        };
        let Ok(json) = read(part.as_bytes(), limits) else {
            self.unread = self.unread.saturating_add(1);
            return;
        };
        if let Some(refusal) = member(&json, wire!("refusal")) {
            let message = member(&refusal, wire!("message"));
            if let Some(Json::String(said)) = message.and_then(|it| member(&it, wire!("shown"))) {
                self.said = Some(said);
            }
            return;
        }
        let document = member(&json, wire!("document"))
            .and_then(|json| rows::document(&write(&json, Style::Compact), &self.this));
        match document {
            Some(document) => self.arriving.push(rows::row(document)),
            None => self.unread = self.unread.saturating_add(1),
        }
    }

    fn take_page(&mut self, result: Result<PageOutput, Error>) -> bool {
        let output = match result {
            Ok(output) => output,
            Err(error) => return self.fail(&error),
        };
        let arrived = std::mem::take(&mut self.arriving);
        if self.anew {
            self.first_read_time = output.first_read_time.clone();
            self.spans_two_times = false;
        }
        self.append(arrived.into_iter().map(|row| (row, false)).collect(), false);
        self.loaded = output.loaded;
        self.next = output.next;
        self.more = if output.more_may_follow {
            More::MayExist
        } else {
            More::None
        };
        self.read_time = output.read_time;
        self.spans_two_times |= output.spans_two_times;
        if let Some(error) = output.error {
            self.failed = Some(crate::app::view::said(tr!(
                "The server stopped before the end of this page (code {code}). What arrived is \
                 shown.",
                code = error.code
            )));
            self.said = error.message.map(|message| message.shown);
            self.wanted = self.pages;
        }
        true
    }

    fn take_listing(&mut self, result: Result<DocumentsListOutput, Error>) -> bool {
        let output = match result {
            Ok(output) => output,
            Err(error) => return self.fail(&error),
        };
        let found: Vec<(DataRow, bool)> = output
            .entries
            .iter()
            .filter_map(|entry| rows::listed(entry, &self.this))
            .collect();
        self.unread = output.entries.len().saturating_sub(found.len());
        self.append(found, true);
        self.loaded = output.loaded;
        self.more = if output.next_page_token.is_some() {
            More::Exist
        } else {
            More::None
        };
        self.next = output.next_page_token;
        self.first_read_time = None;
        self.read_time = None;
        self.spans_two_times = false;
        true
    }

    fn fail(&mut self, error: &Error) -> bool {
        self.arriving.clear();
        let loaded = if self.anew { 0 } else { self.loaded };
        let aim = if self.wanted > self.pages.saturating_add(1) {
            self.loaded
        } else {
            0
        };
        self.asks = LargeRead::of(error, loaded, aim);
        if self.asks.is_none() {
            let what = tr!("The documents were not read.");
            self.failed = Some(refusal(error, &what, LIST_PERMISSION));
            self.wanted = self.pages.max(1);
        }
        false
    }

    fn append(&mut self, arrived: Vec<(DataRow, bool)>, by_listing: bool) {
        if self.anew {
            self.anew = false;
            self.rows = Arc::default();
            self.missing = Arc::default();
            self.discovery = Discovery::default();
            self.selected.clear();
            self.current = None;
            self.looks.open.clear();
            if by_listing || self.by_listing {
                self.sort.clear();
            }
        }
        self.by_listing = by_listing;
        self.read = true;
        self.pages = self.pages.saturating_add(1);
        let rows = Arc::make_mut(&mut self.rows);
        let missing = Arc::make_mut(&mut self.missing);
        for (row, gone) in arrived {
            if gone {
                missing.insert(rows.len());
            }
            rows.push(row);
        }
        let first = self.columns.is_empty() || self.pages == 1;
        let fields: Vec<&Map> = self.rows.iter().map(|row| &row.fields).collect();
        self.discovery.scan(fields.into_iter());
        self.name_columns(first);
        self.reorder();
    }

    /// The columns the loaded rows have. The widths follow the `first` page (UX-201).
    fn name_columns(&mut self, first: bool) {
        let shown = |row: &DataRow, name: &str| {
            row.fields.get(name).map_or(0, |value| match value {
                Value::String(text) => text.chars().take(MEASURED_CHARACTERS).count(),
                Value::Timestamp(_) => TIMESTAMP_CHARACTERS,
                Value::Reference(_) | Value::Map(_) | Value::Array(_) | Value::Bytes(_) => {
                    WIDE_CHARACTERS
                }
                Value::GeoPoint(_) => GEOPOINT_CHARACTERS,
                _ => NUMBER_CHARACTERS,
            })
        };
        let known = |key: &ColumnKey| self.columns.iter().find(|column| column.key == *key);
        let mut columns = Vec::with_capacity(self.discovery.names().len().saturating_add(1));
        let ids = self.rows.iter().map(|row| row.id.chars().count()).max();
        columns.push(Column {
            characters: known(&ColumnKey::Id)
                .filter(|_| !first)
                .map_or(ids.unwrap_or(0), |column| column.characters),
            key: ColumnKey::Id,
            kind: None,
        });
        for name in self.discovery.names() {
            let Some(path) = FieldPath::of(name) else {
                continue;
            };
            let key = ColumnKey::Field(path);
            let mut kinds = self
                .rows
                .iter()
                .filter_map(|row| row.fields.get(name))
                .map(Value::kind)
                .filter(|kind| *kind != Kind::Null);
            let kind = match kinds.next() {
                Some(kind) => Some(kind).filter(|kind| kinds.all(|other| other == *kind)),
                None => Some(Kind::Null),
            };
            let characters = known(&key).filter(|_| !first).map_or_else(
                || {
                    let measured = self.rows.iter().map(|row| shown(row, name)).max();
                    measured.unwrap_or(0)
                },
                |column| column.characters,
            );
            columns.push(Column {
                key,
                kind,
                characters,
            });
        }
        self.columns = Arc::new(columns);
    }

    fn reorder(&mut self) {
        let (order, notes) = if self.sort.is_empty() {
            ((0..self.rows.len()).collect(), Vec::new())
        } else {
            sorted(&self.rows, &self.sort, &rows::metadata())
        };
        self.order = Arc::new(order);
        self.sort_notes = notes;
        self.revision = self.revision.wrapping_add(1);
    }

    // ----- looking ------------------------------------------------------------------------------

    /// Orders the loaded rows by the column named `name`, or as they were read without one
    /// (UX-103). Reads nothing.
    pub fn sort_loaded(&mut self, by: Option<(&str, bool)>) {
        self.sort = by
            .and_then(|(name, descending)| {
                let column = self.columns.iter().find(|column| column.name() == name)?;
                Some(SortKey {
                    column: column.key.clone(),
                    descending,
                })
            })
            .into_iter()
            .collect();
        self.reorder();
    }

    /// Selects the rows at `places` of the order shown; `current` is the one the details show.
    pub fn select(&mut self, places: impl IntoIterator<Item = usize>, current: Option<usize>) {
        let row = |place: usize| self.order.get(place).copied();
        self.selected = places.into_iter().filter_map(row).collect();
        self.current = current.and_then(row);
    }

    #[must_use]
    pub const fn spot(&self) -> &Spot {
        &self.spot
    }

    /// The database references are written relative to.
    #[must_use]
    pub const fn this(&self) -> &DatabaseName {
        &self.this
    }

    /// The loaded documents, in the order they were read.
    #[must_use]
    pub const fn rows(&self) -> &Arc<Vec<DataRow>> {
        &self.rows
    }

    /// The rows in the order they are shown, as places in [`Collection::rows`].
    #[must_use]
    pub const fn order(&self) -> &Arc<Vec<usize>> {
        &self.order
    }

    #[must_use]
    pub const fn columns(&self) -> &Arc<Vec<Column>> {
        &self.columns
    }

    /// How many further fields have no column (FS-022).
    #[must_use]
    pub fn fields_without_column(&self) -> usize {
        self.discovery.not_shown()
    }

    /// The rows that are paths without a document.
    #[must_use]
    pub const fn missing(&self) -> &Arc<BTreeSet<usize>> {
        &self.missing
    }

    #[must_use]
    pub const fn shows_missing(&self) -> bool {
        self.show_missing
    }

    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// The column the loaded rows are ordered by, and whether downwards.
    #[must_use]
    pub fn sort(&self) -> Option<(String, bool)> {
        let key = self.sort.first()?;
        let column = self
            .columns
            .iter()
            .find(|column| column.key == key.column)?;
        Some((column.name(), key.descending))
    }

    /// What in the order is FireCraft's own (UX-202).
    #[must_use]
    pub fn sort_notes(&self) -> &[String] {
        &self.sort_notes
    }

    /// The selected rows, as places in [`Collection::rows`].
    #[must_use]
    pub const fn selected(&self) -> &BTreeSet<usize> {
        &self.selected
    }

    /// The document the details show.
    #[must_use]
    pub fn current(&self) -> Option<(usize, &DataRow)> {
        let at = self.current?;
        Some((at, self.rows.get(at)?))
    }

    /// Where the document of `row` is.
    #[must_use]
    pub fn spot_of(&self, row: usize) -> Option<Spot> {
        self.rows.get(row).map(|row| self.spot.below(&row.id))
    }

    #[must_use]
    pub const fn is_loading(&self) -> bool {
        self.running.is_some()
    }

    /// Whether a page was answered.
    #[must_use]
    pub const fn is_read(&self) -> bool {
        self.read
    }

    #[must_use]
    pub const fn more_rows(&self) -> More {
        self.more
    }

    /// Whether another page can be asked for.
    #[must_use]
    pub const fn has_next(&self) -> bool {
        self.next.is_some()
    }

    #[must_use]
    pub const fn failed(&self) -> Option<&ErrorReport> {
        self.failed.as_ref()
    }

    /// What the server said to a refusal, cleaned: shown as inert text.
    #[must_use]
    pub fn server_said(&self) -> Option<&str> {
        self.said.as_deref()
    }

    /// How many documents arrived that could not be read.
    #[must_use]
    pub const fn unread(&self) -> usize {
        self.unread
    }

    /// The time the rows are of, as the server wrote it, and the first page's when the rows span
    /// two (FS-011); none for a listing, which has none.
    #[must_use]
    pub fn read_times(&self) -> Option<(&str, Option<&str>)> {
        let first = self.first_read_time.as_deref();
        let last = self.read_time.as_deref().or(first)?;
        Some((last, first.filter(|_| self.spans_two_times)))
    }

    /// Whether the rows were read by a listing, page by page.
    #[must_use]
    pub const fn is_by_listing(&self) -> bool {
        self.by_listing
    }

    pub(super) const fn asks(&self) -> Option<LargeRead> {
        self.asks
    }

    /// Every loaded document by its ID, as one value: what the JSON view shows.
    #[must_use]
    pub fn as_value(&self) -> Value {
        Value::Map(
            self.rows
                .iter()
                .enumerate()
                .filter(|(at, _)| !self.missing.contains(at))
                .map(|(_, row)| (row.id.clone(), Value::Map(row.fields.clone())))
                .collect(),
        )
    }

    /// How many documents are loaded and whether there are more (UX-161).
    #[must_use]
    pub fn count(&self) -> String {
        let count = u64::try_from(self.rows.len()).unwrap_or(u64::MAX);
        match self.more {
            More::None => tr!(
                one: "{count} document, all loaded",
                other: "{count} documents, all loaded",
                count = count
            ),
            More::MayExist => tr!(
                one: "{count} document loaded, more may exist",
                other: "{count} documents loaded, more may exist",
                count = count
            ),
            More::Exist => tr!(
                one: "{count} document loaded, more exist",
                other: "{count} documents loaded, more exist",
                count = count
            ),
        }
    }
}
