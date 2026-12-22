//! The tab of a collection: its documents, read a page at a time as a query without a condition,
//! ordered by name (FS-006, FS-009, FS-011), and how the user looks at them. The documents live
//! here only, and go with the tab (FS-012, SEC-091).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use firecraft_engine::commands::firestore::{
    DocumentsListOutput, DocumentsListParams, ListDocuments,
};
use firecraft_engine::commands::firestore_queries::{PageOutput, QueryParams, RunQuery};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::query::{Query, Target, write_query};
use firecraft_model::firestore::{DatabaseName, FieldPath, Kind, Map, Value};
use firecraft_model::json::Style;

use super::halted::{Halted, Why};
use super::rows;
use super::running::{LargeRead, Reader, Running, Step};
use super::spot::Spot;
use super::words::{LIST_PERMISSION, after_unreadable, is_unreadable};
use crate::app::view::said;
use crate::data_views::json_state::{JsonViewState, Prepared};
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
#[derive(Clone, Default)]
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

/// The widths are kept by the names of fields, which are the project's data (SEC-091).
impl std::fmt::Debug for Looks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("looks"))
            .field(wire!("view"), &self.view)
            .field(wire!("as_table"), &self.as_table)
            .field(wire!("details"), &self.details)
            .field(wire!("widths"), &self.widths.len())
            .field(wire!("open"), &self.open.len())
            .field(wire!("json"), &self.json)
            .finish()
    }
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

/// What a read is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Aim {
    /// To take the place of what is shown, from a new first page on, `pages` pages far.
    Anew {
        /// Paths without documents are listed too (FS-008).
        missing: bool,
        pages: usize,
    },
    /// To add the next page to it.
    More,
}

/// Documents that were read together, from a first page on.
#[derive(Default)]
struct Loaded {
    rows: Arc<Vec<DataRow>>,
    missing: Arc<BTreeSet<usize>>,
    /// The rows were read by a listing, not by a query (FS-011).
    by_listing: bool,
    /// How many rows the first page had.
    first: usize,
    pages: usize,
    loaded: u64,
    next: Option<String>,
    more: More,
    first_read_time: Option<String>,
    read_time: Option<String>,
    spans_two_times: bool,
    /// How many documents arrived that this version cannot read.
    unread: u64,
    confirmed: Option<LargeRead>,
}

impl Loaded {
    fn append(&mut self, arrived: Vec<(DataRow, bool)>, by_listing: bool) {
        self.by_listing = by_listing;
        if self.pages == 0 {
            self.first = arrived.len();
        }
        self.pages = self.pages.saturating_add(1);
        let rows = Arc::make_mut(&mut self.rows);
        let missing = Arc::make_mut(&mut self.missing);
        for (row, gone) in arrived {
            if gone {
                missing.insert(rows.len());
            }
            rows.push(row);
        }
    }
}

/// See the module documentation.
pub struct Collection {
    spot: Spot,
    this: DatabaseName,
    pub looks: Looks,

    shown: Loaded,
    discovery: Discovery,
    columns: Arc<Vec<Column>>,
    order: Arc<Vec<usize>>,
    sort: Vec<SortKey>,
    sort_notes: Vec<String>,
    /// Counts the changes of the rows and their order.
    revision: u64,
    selected: BTreeSet<usize>,
    current: Option<usize>,
    /// A page was answered.
    read: bool,

    aim: Aim,
    /// What a read anew has so far: it takes the place of what is shown once it is whole
    /// (FS-012).
    coming: Option<Loaded>,
    running: Option<Reading>,
    /// The documents of the page on its way.
    arriving: Vec<DataRow>,
    arriving_unread: u64,
    said: Option<String>,
    halted: Option<Halted>,
    /// The last refresh that brought nothing, until one succeeds.
    not_refreshed: Option<Halted>,
    asks: Option<LargeRead>,
}

/// Counts only (SEC-091).
impl std::fmt::Debug for Collection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("collection"))
            .field(wire!("rows"), &self.shown.rows.len())
            .field(wire!("more"), &self.shown.more)
            .field(wire!("loading"), &self.running.is_some())
            .field(wire!("selected"), &self.selected.len())
            .finish_non_exhaustive()
    }
}

impl Collection {
    /// The first page of the collection at `spot`, asked for.
    pub(super) fn open(engine: &Reader, spot: Spot, this: DatabaseName) -> Self {
        let mut collection = Self {
            spot,
            this,
            looks: Looks::default(),
            shown: Loaded::default(),
            discovery: Discovery::default(),
            columns: Arc::default(),
            order: Arc::default(),
            sort: Vec::new(),
            sort_notes: Vec::new(),
            revision: 0,
            selected: BTreeSet::new(),
            current: None,
            read: false,
            aim: Aim::More,
            coming: None,
            running: None,
            arriving: Vec::new(),
            arriving_unread: 0,
            said: None,
            halted: None,
            not_refreshed: None,
            asks: None,
        };
        collection.read_anew(engine, false, 1);
        collection
    }

    // ----- reading ------------------------------------------------------------------------------

    /// Reads as many pages again as are there, from a new first one (FS-012). What is shown
    /// stays until they have come.
    pub(super) fn refresh(&mut self, engine: &Reader) {
        self.read_anew(engine, self.shown.by_listing, self.shown.pages.max(1));
    }

    fn read_anew(&mut self, engine: &Reader, missing: bool, pages: usize) {
        self.aim = Aim::Anew { missing, pages };
        self.coming = Some(Loaded::default());
        self.send(engine);
    }

    /// Reads the next page.
    pub(super) fn more(&mut self, engine: &Reader) {
        if self.running.is_none() && self.shown.next.is_some() {
            self.aim = Aim::More;
            self.coming = None;
            self.send(engine);
        }
    }

    /// Asks once more for what a read that was refused, stopped or not agreed to was for.
    pub(super) fn again(&mut self, engine: &Reader) {
        match self.aim {
            _ if self.running.is_some() => {}
            Aim::Anew { missing, pages } => self.read_anew(engine, missing, pages),
            Aim::More => self.more(engine),
        }
    }

    pub(super) fn stop(&mut self) {
        if self.running.take().is_some() {
            self.halt(Halted::stopped);
        }
    }

    pub(super) fn set_show_missing(&mut self, engine: &Reader, show: bool) {
        if self.shown.by_listing != show {
            self.read_anew(engine, show, 1);
        }
    }

    pub(super) fn answer(&mut self, engine: &Reader, go_on: bool) {
        let Some(asks) = self.asks.take() else {
            return;
        };
        if go_on {
            self.reading_mut().confirmed = Some(asks);
            self.send(engine);
        } else {
            self.halt(Halted::declined);
        }
    }

    /// Ends a read that brought nothing: what is shown stays, and `how` says so.
    fn halt(&mut self, how: impl FnOnce(String) -> Halted) {
        self.coming = None;
        self.arriving.clear();
        let what = match self.aim {
            _ if !self.read => tr!("The documents were not read."),
            Aim::Anew { missing, .. } if missing != self.shown.by_listing => {
                if missing {
                    tr!("The paths without documents were not read: what is shown is from before.")
                } else {
                    tr!("The collection was not read without them: what is shown is from before.")
                }
            }
            Aim::Anew { .. } => {
                tr!("The documents were not refreshed: what is shown is from before.")
            }
            Aim::More => tr!("The next page was not read."),
        };
        let refresh = self.read
            && matches!(self.aim, Aim::Anew { missing, .. } if missing == self.shown.by_listing);
        let said = self.said.take();
        let halted = Some(Halted { said, ..how(what) });
        if refresh {
            self.not_refreshed = halted;
        } else {
            self.halted = halted;
        }
    }

    /// Where the page on its way goes.
    fn reading(&self) -> &Loaded {
        self.coming.as_ref().unwrap_or(&self.shown)
    }

    fn reading_mut(&mut self) -> &mut Loaded {
        self.coming.as_mut().unwrap_or(&mut self.shown)
    }

    fn send(&mut self, engine: &Reader) {
        self.halted = None;
        self.said = None;
        self.asks = None;
        self.arriving.clear();
        self.arriving_unread = 0;
        let missing = match self.aim {
            Aim::Anew { missing, .. } => missing,
            Aim::More => self.shown.by_listing,
        };
        let connection = self.spot.connection.clone();
        let database = Some(self.spot.database.clone());
        let path = self.spot.path().unwrap_or_default();
        let into = self.reading();
        let (loaded, next, confirmed) = (into.loaded, into.next.clone(), into.confirmed);
        self.running = if missing {
            let params = DocumentsListParams {
                connection,
                database,
                collection: path.to_owned(),
                page_size: None,
                page_token: next,
                show_missing: true,
                loaded,
            };
            let running = engine.call_confirming::<ListDocuments>(params, confirmed);
            Some(Reading::Listing(running))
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
                    read_time: into.first_read_time.clone().filter(|_| next.is_some()),
                    after: next,
                    record_history: false,
                };
                Reading::Query(engine.call_confirming::<RunQuery>(params, confirmed))
            })
        };
    }

    /// Takes in what arrived. Whether a page was read, once, when one ended.
    pub(super) fn follow(&mut self, engine: &Reader) -> Option<bool> {
        let read = match self.running.as_mut()? {
            Reading::Query(_) => self.follow_query()?,
            Reading::Listing(running) => {
                let result = running.ended()?;
                self.running = None;
                self.take_listing(result)
            }
        };
        if read {
            self.install(engine);
        }
        Some(read)
    }

    /// After a page: reads on to as many as are wanted, or shows what has come.
    fn install(&mut self, engine: &Reader) {
        let wanted = match self.aim {
            Aim::Anew { pages, .. } => pages,
            Aim::More => 0,
        };
        let Some(coming) = self.coming.take() else {
            self.show(false);
            return;
        };
        if coming.pages < wanted && coming.next.is_some() && self.halted.is_none() {
            self.coming = Some(coming);
            self.send(engine);
            return;
        }
        if coming.by_listing != self.shown.by_listing {
            self.sort.clear();
        }
        self.shown = coming;
        self.not_refreshed = None;
        self.discovery = Discovery::default();
        self.selected.clear();
        self.current = None;
        self.looks.open.clear();
        // The text of documents that are gone goes with them; the view writes it again.
        self.looks.json.prepared = Prepared::default();
        self.looks.json.matches.clear();
        self.show(true);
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
    pub(super) fn take_part(&mut self, part: &str) {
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
            self.arriving_unread = self.arriving_unread.saturating_add(1);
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
            None => self.arriving_unread = self.arriving_unread.saturating_add(1),
        }
    }

    fn take_page(&mut self, result: Result<PageOutput, Error>) -> bool {
        let output = match result {
            Ok(output) => output,
            Err(error) => return self.fail(&error),
        };
        if let Some(error) = output.error {
            self.said = error.message.map(|message| message.shown);
            if self.read && self.coming.is_some() {
                // A part of the answer does not take the place of what is there.
                let next = if is_unreadable(error.code) {
                    after_unreadable()
                } else {
                    tr!(
                        "The server stopped before the end (code {code}). Choose Try again.",
                        code = error.code
                    )
                };
                self.halt(|what| Halted::stopped_by_server(what, next));
                return false;
            }
            let mut report = if is_unreadable(error.code) {
                said(tr!(
                    "This page was read only in part. What arrived is shown."
                ))
            } else {
                said(tr!(
                    "The server stopped before the end of this page (code {code}). What arrived \
                     is shown.",
                    code = error.code
                ))
            };
            if is_unreadable(error.code) {
                report.next_step = after_unreadable();
            }
            self.halted = Some(Halted {
                why: Why::Refused,
                report,
                said: self.said.take(),
            });
        }
        let arrived = std::mem::take(&mut self.arriving);
        let unread = self.arriving_unread;
        let into = self.reading_mut();
        if into.pages == 0 {
            into.first_read_time = output.first_read_time;
        }
        into.append(arrived.into_iter().map(|row| (row, false)).collect(), false);
        into.unread = into.unread.saturating_add(unread);
        into.loaded = output.loaded;
        into.next = output.next;
        into.more = if output.more_may_follow {
            More::MayExist
        } else {
            More::None
        };
        into.read_time = output.read_time;
        into.spans_two_times |= output.spans_two_times;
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
        let lost = output.entries.len().saturating_sub(found.len());
        let lost = u64::try_from(lost).unwrap_or(u64::MAX);
        let into = self.reading_mut();
        into.append(found, true);
        into.unread = into.unread.saturating_add(lost);
        into.loaded = output.loaded;
        into.more = if output.next_page_token.is_some() {
            More::Exist
        } else {
            More::None
        };
        into.next = output.next_page_token;
        true
    }

    fn fail(&mut self, error: &Error) -> bool {
        // Agreeing to a refresh agrees to as many as are there.
        let aim = match self.aim {
            Aim::Anew { pages, .. } if pages > 1 => self.shown.loaded,
            _ => 0,
        };
        self.asks = LargeRead::of(error, self.reading().loaded, aim);
        if self.asks.is_none() {
            self.halt(|what| Halted::refused(error, &what, LIST_PERMISSION));
        }
        false
    }

    /// Shows the rows as they are now, all of them `anew` or with a page more.
    fn show(&mut self, anew: bool) {
        self.read = true;
        let fields: Vec<&Map> = self.shown.rows.iter().map(|row| &row.fields).collect();
        self.discovery.scan(fields.into_iter());
        self.name_columns(anew);
        self.reorder();
    }

    /// The columns the loaded rows have. The widths follow the first page (UX-201).
    fn name_columns(&mut self, anew: bool) {
        let shown = |row: &DataRow, name: &str| {
            row.fields.get(name).map(|value| match value {
                Value::String(text) => text.chars().take(MEASURED_CHARACTERS).count(),
                Value::Timestamp(_) => TIMESTAMP_CHARACTERS,
                Value::Reference(_) | Value::Map(_) | Value::Array(_) | Value::Bytes(_) => {
                    WIDE_CHARACTERS
                }
                Value::GeoPoint(_) => GEOPOINT_CHARACTERS,
                _ => NUMBER_CHARACTERS,
            })
        };
        let rows = &self.shown.rows;
        let first = rows.get(..self.shown.first).unwrap_or(rows);
        let known = |key: &ColumnKey| {
            let mut columns = self.columns.iter().filter(|_| !anew);
            columns.find(|column| column.key == *key)
        };
        let mut columns = Vec::with_capacity(self.discovery.names().len().saturating_add(1));
        let ids = first.iter().map(|row| row.id.chars().count()).max();
        columns.push(Column {
            characters: known(&ColumnKey::Id).map_or(ids.unwrap_or(0), |column| column.characters),
            key: ColumnKey::Id,
            kind: None,
        });
        for name in self.discovery.names() {
            let Some(path) = FieldPath::of(name) else {
                continue;
            };
            let key = ColumnKey::Field(path);
            let mut kinds = rows
                .iter()
                .filter_map(|row| row.fields.get(name))
                .map(Value::kind)
                .filter(|kind| *kind != Kind::Null);
            let kind = match kinds.next() {
                Some(kind) => Some(kind).filter(|kind| kinds.all(|other| other == *kind)),
                None => Some(Kind::Null),
            };
            let characters = known(&key).map_or_else(
                || {
                    let widest =
                        |rows: &[DataRow]| rows.iter().filter_map(|row| shown(row, name)).max();
                    widest(first).or_else(|| widest(rows)).unwrap_or(0)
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
            ((0..self.shown.rows.len()).collect(), Vec::new())
        } else {
            sorted(&self.shown.rows, &self.sort, &rows::metadata())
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
        &self.shown.rows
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
        &self.shown.missing
    }

    #[must_use]
    pub const fn shows_missing(&self) -> bool {
        self.shown.by_listing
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
        Some((at, self.shown.rows.get(at)?))
    }

    /// Where the document of `row` is.
    #[must_use]
    pub fn spot_of(&self, row: usize) -> Option<Spot> {
        self.shown.rows.get(row).map(|row| self.spot.below(&row.id))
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
        self.shown.more
    }

    /// Whether another page can be asked for.
    #[must_use]
    pub const fn has_next(&self) -> bool {
        self.shown.next.is_some()
    }

    /// Why the last read brought nothing, or not all.
    /// Why what is shown is from before a refresh: until one has succeeded, whatever else was
    /// read since (FS-012).
    #[must_use]
    pub const fn not_refreshed(&self) -> Option<&Halted> {
        self.not_refreshed.as_ref()
    }

    #[must_use]
    pub const fn halted(&self) -> Option<&Halted> {
        self.halted.as_ref()
    }

    /// How many documents arrived that could not be read.
    #[must_use]
    pub const fn unread(&self) -> u64 {
        self.shown.unread
    }

    /// The time the rows are of, as the server wrote it, and the first page's when the rows span
    /// two (FS-011); none for a listing, which has none.
    #[must_use]
    pub fn read_times(&self) -> Option<(&str, Option<&str>)> {
        let first = self.shown.first_read_time.as_deref();
        let last = self.shown.read_time.as_deref().or(first)?;
        Some((last, first.filter(|_| self.shown.spans_two_times)))
    }

    /// Whether the rows were read by a listing, page by page.
    #[must_use]
    pub const fn is_by_listing(&self) -> bool {
        self.shown.by_listing
    }

    pub(super) const fn asks(&self) -> Option<LargeRead> {
        self.asks
    }

    /// Every loaded document by its ID, as one value: what the JSON view shows.
    #[must_use]
    pub fn as_value(&self) -> Value {
        Value::Map(
            self.shown
                .rows
                .iter()
                .enumerate()
                .filter(|(at, _)| !self.shown.missing.contains(at))
                .map(|(_, row)| (row.id.clone(), Value::Map(row.fields.clone())))
                .collect(),
        )
    }

    /// How many documents are loaded and whether there are more (UX-161).
    #[must_use]
    pub fn count(&self) -> String {
        let count = u64::try_from(self.shown.rows.len()).unwrap_or(u64::MAX);
        match self.shown.more {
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
