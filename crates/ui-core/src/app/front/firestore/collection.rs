//! The tab of a collection: its documents, read a page at a time as a query without a condition,
//! ordered by name (FS-006, FS-009, FS-011), or as the query that the user ran, and how the user
//! looks at them. The documents live here only, and go with the tab (FS-012, SEC-091).

mod arranged;
mod below;
mod expanding;
mod landing;
mod loaded;
mod panels;
mod viewed;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use firecraft_engine::commands::firestore::{
    DocumentsListOutput, DocumentsListParams, ListDocuments,
};
use firecraft_engine::commands::firestore_queries::{PageOutput, QueryParams, RunQuery};
use firecraft_engine::{Recorded, RunRecord};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::query::{
    Answers, DOCUMENT_NAME, Direction, Order, Parameter, Query, is_document_name,
    start_after_document, write_query,
};
use firecraft_model::firestore::{
    DatabaseName, Document, DocumentPath, Edition, FieldPath, Kind, Map, Timestamp,
};
use firecraft_model::json::{Style, write};

pub use self::arranged::Laid;
pub(super) use self::arranged::{Arranged, Arranges, Ids};
use self::below::{Below, Tops, tops_of};
use self::expanding::Expanding;
pub use self::expanding::{Expansion, TreeDeed};
pub(super) use self::loaded::Tally;
use self::loaded::{Lens, Loaded};
pub use self::loaded::{Ordered, Rows};
use self::panels::Panels;
pub use self::panels::{
    Item, Panel, PanelItem, PanelOf, PanelPath, PanelView, PanelsSeen, ShownPanels,
};
use super::counting::counted;
use super::document::Section;
use super::halted::Halted;
use super::library::{Mark, Origin};
use super::many::Among;
use super::query::check::collection_at;
use super::query::fields::{Known, KnownFields};
use super::query::index::{Refusal, member, part_of, refusal_in};
use super::query::local::LocalFilter;
use super::query::totals::Totals;
use super::query::{Builder, Mode, given, in_short};
use super::rows;
use super::running::{LargeRead, Reader, Running, Step};
use super::spot::Spot;
use super::words::{Sought, after_unreadable, is_unreadable};
use crate::app::view::said;
use crate::data_views::json_state::{JsonForm, JsonViewState, Prepared};
use crate::data_views::layout::{ColumnKey, ColumnLayout};
use crate::data_views::list::List;
use crate::data_views::listed_json::ListedJson;
use crate::data_views::rows::{DataRow, MAX_SORT_KEYS, Marks, More, ReadAt, SortKey};
use crate::data_views::settings::DisplaySettings;
use crate::data_views::tree_nodes::{LoadedChildren, NodePath, Step as TreeStep};
use crate::dates::SystemTime;
use crate::dates::number;
use crate::tokens::data::{LET_GO_AT_ONCE, TAKEN_AT_ONCE, TAKEN_BYTES};
use crate::wire;

/// How the documents are shown (FS-020).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DataView {
    #[default]
    Table,
    Tree,
    Json,
    /// A path in adjacent panels (UX-214).
    Panels,
}

impl DataView {
    /// Those that the interface offers.
    pub const ALL: [Self; 3] = [Self::Table, Self::Tree, Self::Json];

    /// Those that a tab can be kept with.
    pub(super) const KEPT: [Self; 4] = [Self::Table, Self::Tree, Self::Json, Self::Panels];

    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Table => tr!("Table"),
            Self::Tree => tr!("Tree"),
            Self::Json => tr!("JSON"),
            Self::Panels => tr!("Panels"),
        }
    }
}

/// How the user looks at the documents. Changing it reads nothing again.
#[derive(Clone, Default)]
pub struct Looks {
    pub view: DataView,
    /// The table in place of cards in the Compact class (UX-043).
    pub as_table: bool,
    /// Whether maps and arrays are previewed on their line, where the user chose it for this view
    /// (UX-204). Without a choice, Settings says it.
    pub previews: Option<bool>,
    /// Whether the details panel is open; none until the tab is shown, which opens it as the
    /// user left it in a window of this width (UX-002).
    pub details: Option<bool>,
    /// What the details panel shows of the current document (FS-027).
    pub section: Section,
    /// Which JSON that is.
    pub beside: JsonForm,
    /// The runs of the database are shown in place of the written query.
    pub runs: bool,
    /// The runs of the whole database, not only those that read this collection.
    pub all_runs: bool,
    /// How many times the user asked for more of the runs than are listed at first.
    pub more_runs: usize,
    /// The open nodes of the tree.
    pub open: HashSet<NodePath>,
    pub json: JsonViewState,
}

/// The open nodes are named by fields, which are the project's data (SEC-091).
impl std::fmt::Debug for Looks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("looks"))
            .field(wire!("view"), &self.view)
            .field(wire!("as_table"), &self.as_table)
            .field(wire!("previews"), &self.previews)
            .field(wire!("details"), &self.details)
            .field(wire!("section"), &self.section)
            .field(wire!("runs"), &self.runs)
            .field(wire!("open"), &self.open.len())
            .field(wire!("json"), &self.json)
            .finish()
    }
}

/// A column of the table: the ID, or a field at the top of the documents (FS-022), of a map that is
/// split (UX-106) or that the user asked for (UX-200).
#[derive(Clone, PartialEq, Eq)]
pub struct Column {
    pub key: ColumnKey,
    /// The type of its values, when all the loaded ones share it. A null says that a value is
    /// missing, so it counts only when there is nothing else.
    pub kind: Option<Kind>,
    /// The most characters a value of the first page shows.
    pub characters: usize,
    /// It is shown itself: a map that is split is shown beside its fields only while a row holds
    /// something there that their columns do not show (UX-106).
    pub itself: bool,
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

/// What the rows are read by.
#[derive(Clone, Default, PartialEq, Eq)]
enum Source {
    /// A listing, with the paths that have no document (FS-008).
    #[default]
    Listing,
    Query(Arc<Asked>),
}

impl Source {
    /// The same, as another run.
    fn once_more(self) -> Self {
        match self {
            Self::Listing => Self::Listing,
            Self::Query(asked) => Self::Query(Arc::new(asked.once_more())),
        }
    }

    /// Whether it is a query that no run was made of.
    fn never_ran(&self) -> bool {
        match self {
            Self::Listing => false,
            Self::Query(asked) => asked.entry() == Entry::NeverRan,
        }
    }
}

/// A query, and what was answered to it when it ran.
struct Asked {
    query: Query,
    answers: Answers,
    /// What its runs said of the history. Every tab that has this query from the same run, and
    /// what is kept of one, finds it here, whenever it is said.
    noted: Mutex<Noted>,
}

/// What the runs of one query with one set of answers said of their entry of the history.
#[derive(Clone, Default)]
struct Noted {
    /// The one that was told last. They all hold the same query and answers.
    entry: Option<u64>,
    /// It ran, whether or not an entry was kept.
    ran: bool,
    /// The runs that have not said it yet, the oldest first.
    asked: Vec<RunRecord>,
}

/// The entry of the history that a query became (FS-055, UX-024).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    /// It never ran: it was refused, or waits for an answer of the user's.
    NeverRan,
    /// It ran, and there is none.
    NotKept,
    Is(u64),
    /// A run has not said it yet. The one of an earlier run holds the same.
    Expected(Option<u64>),
}

impl PartialEq for Asked {
    /// What is asked counts, not which run it was.
    fn eq(&self, other: &Self) -> bool {
        self.query == other.query && self.answers == other.answers
    }
}

impl Eq for Asked {}

/// What was run in a tab last, as far as it may be needed to say which run that was: a run that is
/// refused, or that waits for an answer, turns out not to have been one, and then the one before
/// it is the last (UX-024).
#[derive(Clone, Default)]
struct Runs(Vec<Arc<Asked>>);

impl Runs {
    /// `asked` was sent, and may become a run.
    fn sent(&mut self, asked: Arc<Asked>) {
        let is_other = |it: &Arc<Asked>| !Arc::ptr_eq(it, &asked);
        self.0
            .retain(|it| is_other(it) && it.entry() != Entry::NeverRan);
        // Of the documents and of the totals, what came before one that did run is not the last.
        for totals in [false, true] {
            let last = self.0.iter().rposition(|it| {
                it.calculates() == totals && !matches!(it.entry(), Entry::Expected(None))
            });
            if let Some(last) = last {
                let mut at = 0_usize;
                self.0.retain(|it| {
                    let stays = at >= last || it.calculates() != totals;
                    at = at.saturating_add(1);
                    stays
                });
            }
        }
        self.0.push(asked);
    }

    /// The run that the tab comes back with when `written` is what stands there: the last one, or
    /// one of the same documents with the same answers that asked for exactly what is written.
    fn last(&self, written: Option<&Query>) -> Option<&Arc<Asked>> {
        let mut ran = self.0.iter().rev();
        let last = ran.find(|it| it.entry() != Entry::NeverRan)?;
        let mut same = ran.filter(|it| {
            it.entry() != Entry::NeverRan
                && it.answers == last.answers
                && rows_of(&it.query) == rows_of(&last.query)
                && Some(&in_place(&it.query)) == written
        });
        if Some(&in_place(&last.query)) == written {
            return Some(last);
        }
        same.next().or(Some(last))
    }
}

impl Asked {
    fn new(query: Query, answers: Answers) -> Self {
        Self {
            query,
            answers,
            noted: Mutex::default(),
        }
    }

    /// The same, to be run again: the entry of the run before stands for it until then.
    fn once_more(&self) -> Self {
        Self {
            query: self.query.clone(),
            answers: self.answers.clone(),
            noted: Mutex::new(self.noted().clone()),
        }
    }

    /// Whether counts, sums or averages were asked for, and not documents.
    const fn calculates(&self) -> bool {
        !self.query.aggregations.is_empty()
    }

    fn noted(&self) -> MutexGuard<'_, Noted> {
        self.noted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// It is the entry `number` of the history.
    fn kept_as(self, number: u64) -> Self {
        {
            let mut noted = self.noted();
            noted.entry = Some(number);
            noted.ran = true;
        }
        self
    }

    /// It runs, and `record` tells which entry that becomes.
    fn runs(&self, record: RunRecord) {
        self.noted().asked.push(record);
    }

    fn entry(&self) -> Entry {
        let mut noted = self.noted();
        let Noted { entry, ran, asked } = &mut *noted;
        asked.retain(|record| {
            match record.now() {
                Recorded::NotYet | Recorded::OnItsWay => return true,
                Recorded::NotRun => {}
                Recorded::NotKept => *ran = true,
                Recorded::As(number) => {
                    *entry = Some(number);
                    *ran = true;
                }
            }
            false
        });
        match (*entry, *ran) {
            (known, _) if !asked.is_empty() => Entry::Expected(known),
            (Some(number), _) => Entry::Is(number),
            (None, true) => Entry::NotKept,
            (None, false) => Entry::NeverRan,
        }
    }
}

/// What a read is for.
#[derive(Clone, PartialEq, Eq)]
enum Aim {
    /// To take the place of what is shown, from a new first page on, `pages` pages far.
    Anew {
        by: Source,
        pages: usize,
        /// The user ran the query: its results are shown as they come (FS-052), and the history
        /// notes it (FS-055).
        run: bool,
    },
    /// To add the next page to it.
    More,
}

/// How a tab looks at a collection, as far as it is kept for later and for another tab (UX-024).
#[derive(Clone, Default, PartialEq)]
pub(super) struct Outlook {
    pub view: DataView,
    pub as_table: bool,
    /// Whether maps and arrays are previewed, when that was chosen for this view (UX-204).
    pub previews: Option<bool>,
    /// What the details show.
    pub section: Section,
    /// The order of FireCraft's own that the loaded rows stand in.
    pub sort: Vec<SortKey>,
    /// The layout of the columns, when the user arranged them.
    pub columns: Option<ColumnLayout>,
    /// What is chosen in the panels (UX-214).
    pub panels: Arc<PanelPath>,
    /// The name of the saved view that is applied (UX-213). The columns are the tab's own then.
    pub saved: Option<Arc<str>>,
}

/// What a tab keeps of a collection that it went away from: the query as it was written, the one
/// that was run, the local filter and the view; never a document (UX-023, FS-012).
#[derive(Clone)]
pub(super) struct Kept {
    builder: Builder,
    filter: LocalFilter,
    opened: Opened,
    by: Source,
    runs: Runs,
    looked: Arc<Outlook>,
    /// With the filters of the panels, which `looked` has not.
    panels: Panels,
    details: Option<bool>,
}

/// How the query that is written came here, and what was answered to it.
#[derive(Clone, Default)]
struct Opened {
    /// The saved query it was opened from or saved as.
    origin: Option<Origin>,
    /// What was answered last, to begin the next question with. In memory only.
    answered: Option<Answered>,
    /// Which query it is.
    mark: Mark,
    /// The revision of the builder when a query was opened in it: until it changes, another one
    /// may take its place.
    revision: Option<u64>,
}

/// What was answered, and to which parameters.
#[derive(Clone, Default)]
pub(super) struct Answered {
    pub to: Vec<Parameter>,
    pub answers: Answers,
}

impl Answered {
    pub(super) fn new(query: &Query, answers: Answers) -> Self {
        Self {
            to: query.parameters.clone(),
            answers,
        }
    }
}

/// See the module documentation.
pub struct Collection {
    spot: Spot,
    this: DatabaseName,
    pub looks: Looks,
    /// The query being written.
    pub builder: Builder,
    opened: Opened,
    runs: Runs,
    /// Its counts, sums and averages.
    totals: Totals,
    /// The count of the written query that was taken by itself (FS-202).
    automatic: Totals,
    /// What of the loaded rows is shown.
    filter: LocalFilter,

    shown: Loaded,
    columns: Arc<Vec<Column>>,
    arranged: Arranged,
    /// Counts the changes of the rows and their order.
    revision: u64,
    /// The revision of the last change that was not rows more after those there were.
    base: u64,
    /// Counts how often the rows were loaded anew.
    loads: u64,
    selected: Arc<BTreeSet<usize>>,
    /// The rows were selected all at once, not picked.
    selected_all: bool,
    current: Option<usize>,
    /// A page was answered.
    read: bool,

    aim: Aim,
    /// What a read anew has so far: it takes the place of what is shown once it is whole
    /// (FS-012).
    coming: Option<Loaded>,
    running: Option<Reading>,
    /// When the page on its way, or the last, was read.
    page_read: ReadAt,
    /// The documents of the page on its way.
    arriving: Vec<DataRow>,
    arriving_unread: u64,
    refusal: Refusal,
    halted: Option<Halted>,
    /// The last refresh that brought nothing, until one succeeds.
    not_refreshed: Option<Halted>,
    asks: Option<LargeRead>,
    /// The fields of the loaded rows, and the revision they are of.
    known: RefCell<KnownSoFar>,
    /// Their JSON, once it was looked at.
    written: Option<Written>,
    /// What the tree has loaded below the documents.
    below: Below,
    /// Everything below a node of the tree is being expanded.
    expanding: Option<Expanding>,
    /// Counts the changes of what is below the documents.
    tree_revision: u64,
    panels: Panels,
    /// More of a page is there than was taken in.
    behind: bool,
    /// Rows that others took the place of, which are let go a part at a time.
    leaving: Rows,
}

/// How far the rows were read for something, which goes on where rows were added.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Reached {
    base: u64,
    rows: usize,
}

/// The fields of the loaded rows, as far as they were read.
#[derive(Default)]
struct KnownSoFar {
    reached: Reached,
    fields: KnownFields,
    list: Rc<Vec<Known>>,
}

struct Written {
    reached: Reached,
    json: ListedJson,
}

/// Where a document is among the rows, followed while others come.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sighting {
    reached: Reached,
    row: Option<usize>,
}

impl Kept {
    /// Notes that the query, if it is the one of `mark`, was saved while the tab was elsewhere.
    pub(super) fn was_saved(&mut self, mark: &Mark, origin: &Origin) {
        if Arc::ptr_eq(&self.opened.mark, mark) {
            self.opened.origin = Some(origin.clone());
        }
    }

    /// What is kept for the collection at `spot` in place of what a restarted tab showed: a query
    /// as its entry of the history has it, or none, and the view (UX-024).
    pub(super) fn restored(
        spot: &Spot,
        this: &DatabaseName,
        query: Option<(u64, Query, Answers)>,
        looked: Arc<Outlook>,
    ) -> Self {
        let mut builder = Builder::new(spot.clone(), this.clone());
        let mut opened = Opened::default();
        let mut runs = Runs::default();
        let by = match query {
            Some((entry, query, answers)) => {
                builder.put(&query);
                opened.answered = Some(Answered::new(&query, answers.clone()));
                let ran = Arc::new(Asked::new(query, answers).kept_as(entry));
                runs.sent(Arc::clone(&ran));
                Source::Query(if ran.calculates() {
                    // What is calculated is asked for apart, and only when the user says so.
                    let rows = rows_of(&ran.query);
                    Arc::new(Asked::new(rows, ran.answers.clone()))
                } else {
                    ran
                })
            }
            None => plain_at(spot),
        };
        Self {
            builder,
            // Its values are not in the record (UX-024).
            filter: LocalFilter::new(spot.clone(), this.clone()),
            opened,
            by,
            runs,
            panels: Panels::at(&looked.panels),
            looked,
            details: None,
        }
    }

    /// The same for the collection at `spot` of another connection or database: what was written
    /// means the documents there. What was answered, the saved query that it came from, its
    /// cursors and the local filter belong to the old place and stay behind, and a query that
    /// needs an answer is only written (UX-309).
    pub(super) fn moved(self, spot: &Spot, this: &DatabaseName) -> Self {
        let by = match &self.by {
            Source::Query(asked) if !asked.query.needs_answers() => {
                let mut ran = self.builder.emptied();
                ran.put(&asked.query);
                let ran = ran.moved(spot, this);
                let checked = ran.checked(Edition::Enterprise);
                checked.query.as_ref().map(|query| {
                    // It has not run there.
                    let asked = Asked::new(rows_of(query), Answers::default());
                    Source::Query(Arc::new(asked))
                })
            }
            _ => None,
        };
        Self {
            builder: self.builder.moved(spot, this),
            filter: LocalFilter::new(spot.clone(), this.clone()),
            opened: Opened::default(),
            by: by.unwrap_or_else(|| plain_at(spot)),
            // They were of the old place.
            runs: Runs::default(),
            panels: self.panels.without_filters(),
            ..self
        }
    }

    /// The query that was run here last, and how the written one stands to it.
    pub(super) fn ran(&self) -> Ran {
        let plain = plain_at(self.builder.spot());
        Ran::of(&self.builder, &self.by, &self.runs, &plain)
    }

    pub(super) const fn outlook(&self) -> &Arc<Outlook> {
        &self.looked
    }

    /// The query that was run.
    pub(super) fn query(&self) -> Option<&Query> {
        match &self.by {
            Source::Listing => None,
            Source::Query(asked) => Some(&asked.query),
        }
    }

    /// What it asks, in a few words; none for the whole collection.
    pub(super) fn in_short(&self) -> Option<String> {
        self.query().and_then(in_short)
    }
}

/// The whole collection at `spot`, by its names.
fn plain_at(spot: &Spot) -> Source {
    collection_at(spot).map_or(Source::Listing, |target| {
        let asked = Asked::new(Query::new(target), Answers::default());
        Source::Query(Arc::new(asked))
    })
}

/// How the query that is written stands to the one that was run last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Standing {
    /// Nothing is written, or what was run.
    #[default]
    AsRun,
    /// It asks for the same documents, and what it calculates was not calculated.
    WithTotals,
    Edited,
    NeverRun,
}

/// What was run in a tab last, for the session (UX-024).
#[derive(Clone, Default)]
pub(super) struct Ran {
    /// None for the whole collection.
    query: Option<Arc<Asked>>,
    pub stands: Standing,
}

impl Ran {
    /// `by` is what the rows are read by, or are to be once they are loaded.
    fn of(builder: &Builder, by: &Source, runs: &Runs, plain: &Source) -> Self {
        // The limits of an edition decide whether it can run, not what it asks.
        let written = builder.checked(Edition::Enterprise);
        let written = written.query.as_ref().map(in_place);
        let whole = match plain {
            Source::Query(asked) => Some(&asked.query),
            Source::Listing => None,
        };
        let shows_all = by == plain || *by == Source::Listing;
        let writes_all = builder.is_blank() || (written.is_some() && written.as_ref() == whole);
        if shows_all && writes_all {
            return Self::default();
        }
        // What is shown was read by a run of just what is written: that is the one, whatever was
        // calculated since.
        let shown = match by {
            Source::Query(asked) => Some(asked).filter(|it| {
                it.entry() != Entry::NeverRan && Some(&in_place(&it.query)) == written.as_ref()
            }),
            Source::Listing => None,
        };
        let last = shown.or_else(|| runs.last(written.as_ref()));
        // The whole collection has no entry of its own to come back with.
        let last =
            last.filter(|asked| asked.calculates() || Some(&in_place(&asked.query)) != whole);
        let ran = last.map(|asked| &asked.query).or(whole);
        let same =
            |of: fn(&Query) -> Query| written.is_some() && written.as_ref().map(of) == ran.map(of);
        let calculates = |query: &Query| !query.aggregations.is_empty();
        let stands = if last.is_some() && same(in_place) {
            Standing::AsRun
        } else if same(rows_of)
            && written.as_ref().is_some_and(calculates)
            && !ran.is_some_and(calculates)
        {
            Standing::WithTotals
        } else if last.is_some() {
            Standing::Edited
        } else {
            Standing::NeverRun
        };
        Self {
            query: last.map(Arc::clone),
            stands,
        }
    }

    /// Its entry of the history; none for the whole collection.
    pub(super) fn entry(&self) -> Option<Entry> {
        self.query.as_ref().map(|asked| asked.entry())
    }
}

/// `query` as the tab of its database has it.
fn in_place(query: &Query) -> Query {
    Query {
        database: None,
        ..query.clone()
    }
}

/// What of `query` decides which documents are read: what is calculated is asked for apart, and
/// the tab is of its database.
fn rows_of(query: &Query) -> Query {
    Query {
        aggregations: Vec::new(),
        database: None,
        ..query.clone()
    }
}

/// Counts only (SEC-091).
impl std::fmt::Debug for Collection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("collection"))
            .field(wire!("rows"), &self.shown.rows.len())
            .field(wire!("more"), &self.shown.more)
            .field(wire!("loading"), &self.running.is_some())
            .field(wire!("selected"), &self.selected.len())
            .field(wire!("unread"), &self.unread())
            .finish_non_exhaustive()
    }
}

/// Why nothing is done with everything of a result of which `unread` documents cannot be read.
pub(super) fn not_all(unread: u64) -> Option<String> {
    (unread > 0).then(|| {
        tr!(
            one: "{count} document of this result cannot be read here, so nothing is done with \
                  all of it at once. Select the rows you mean in the table, one by one or as a \
                  range.",
            other: "{count} documents of this result cannot be read here, so nothing is done \
                    with all of it at once. Select the rows you mean in the table, one by one \
                    or as a range.",
            count = unread
        )
    })
}

impl Collection {
    /// The first page of the collection at `spot`, asked for.
    pub(super) fn open(engine: &Reader, spot: Spot, this: DatabaseName) -> Self {
        let mut collection = Self::new(spot, this);
        let plain = collection.plain();
        collection.read_anew(engine, plain, 1, false);
        collection
    }

    /// The collection that the tab went back to, as it `kept` it. With `again`, the query that
    /// was run there runs once more, which is a run of its own (FS-055); otherwise the whole
    /// collection is read, and the query stays written.
    pub(super) fn open_again(
        engine: &Reader,
        spot: Spot,
        this: DatabaseName,
        kept: Kept,
        again: bool,
    ) -> Self {
        let (mut collection, by, run) = Self::as_kept(spot, this, kept, again);
        // It is a run of its own, whatever is known of the one before.
        let by = if run { by.once_more() } else { by };
        collection.read_anew(engine, by, 1, run);
        collection
    }

    /// The same collection where its connection leads now, `this`, of which nothing was read:
    /// `halted` says why. The query stays, as it does for a tab that is moved there (UX-309), and is
    /// read by when the user asks for it.
    pub(super) fn led_elsewhere(&self, this: DatabaseName, halted: Halted) -> Self {
        let spot = self.spot.clone();
        let (mut collection, by, run) = match self.leave() {
            Some(kept) => {
                let kept = kept.moved(&spot, &this);
                Self::as_kept(spot, this, kept, true)
            }
            None => {
                let collection = Self::new(spot, this);
                let plain = collection.plain();
                (collection, plain, false)
            }
        };
        // Where nothing was asked for, there is nothing to say of it.
        if !self.waits() {
            collection.aim = Aim::Anew { by, pages: 1, run };
            collection.halted = Some(halted);
        }
        collection.looks.runs = self.looks.runs;
        collection.revision = self.revision.wrapping_add(1);
        collection.base = collection.revision;
        collection.loads = self.loads.wrapping_add(1);
        collection
    }

    /// The collection with what a tab `kept` of it, of which nothing was asked yet; what it is to be
    /// read by, and whether that is a run.
    fn as_kept(spot: Spot, this: DatabaseName, kept: Kept, again: bool) -> (Self, Source, bool) {
        let mut collection = Self::new(spot, this);
        // It was looked at before: the default view is for what is opened.
        collection.be_settled();
        collection.builder = kept.builder;
        collection.filter = kept.filter;
        collection.opened = kept.opened;
        collection.runs = kept.runs;
        let looked = kept.looked;
        collection.looks.view = looked.view;
        collection.looks.as_table = looked.as_table;
        collection.looks.previews = looked.previews;
        collection.looks.section = looked.section;
        collection.looks.details = kept.details;
        collection.panels = kept.panels;
        let plain = collection.plain();
        let same = again || kept.by == plain;
        let by = if again { kept.by } else { plain.clone() };
        if same {
            // Until something is read, what is shown stands for what was: its rows stood so.
            collection.shown.by = by.clone();
            collection.shown.sort.clone_from(&looked.sort);
            collection.begin_layout(looked.columns.clone());
            if let Some(name) = &looked.saved {
                collection.be_view(name);
            }
        }
        let run = by != plain && matches!(by, Source::Query(_));
        (collection, by, run)
    }

    /// What there is to keep of it when the tab goes elsewhere; none when nothing was written
    /// or chosen here.
    pub(super) fn leave(&self) -> Option<Kept> {
        let by = self.asked_by();
        let details = self.looks.details;
        let looked = self.outlook();
        let looks = details == Some(true) || looked != Outlook::default();
        let filters = !self.filter.is_empty() || self.panels.are_filtered();
        let anything = by != self.plain() || !self.builder.is_blank() || looks || filters;
        anything.then(|| Kept {
            builder: self.builder.clone(),
            filter: self.filter.clone(),
            opened: self.opened.clone(),
            by,
            runs: self.runs.clone(),
            looked: Arc::new(looked),
            panels: self.panels.clone(),
            details,
        })
    }

    /// How the user looks at it now.
    pub(super) fn outlook(&self) -> Outlook {
        let stands = self.asked_by() == self.shown.by;
        Outlook {
            view: self.looks.view,
            as_table: self.looks.as_table,
            previews: self.looks.previews,
            section: self.looks.section,
            sort: if stands {
                self.shown.sort.clone()
            } else {
                Vec::new()
            },
            columns: self.arranged.layout(),
            panels: Arc::clone(self.panel_path()),
            saved: self.laid().saved_view().map(Arc::from),
        }
    }

    /// What its rows are read by, or are asked for by.
    fn asked_by(&self) -> Source {
        match &self.aim {
            // It was asked for, and has not answered yet.
            Aim::Anew { by, run, .. } if *run || !self.read => by.clone(),
            _ if self.read => self.shown.by.clone(),
            _ => self.plain(),
        }
    }

    /// The query that was run here last, and how the written one stands to it.
    pub(super) fn ran(&self) -> Ran {
        let (by, plain) = (self.asked_by(), self.plain());
        Ran::of(&self.builder, &by, &self.runs, &plain)
    }

    /// The tab for the collection at `spot` that shows `query` in place of it, run.
    pub(super) fn open_with(
        engine: &Reader,
        spot: Spot,
        this: DatabaseName,
        query: &Query,
        edition: Edition,
    ) -> Self {
        let mut collection = Self::new(spot, this);
        collection.builder.put(query);
        collection.builder.open = true;
        collection.run(engine, edition, Answers::default());
        collection
    }

    /// Writes `query` in the builder in place of what is there, and sends nothing. `answers`
    /// are what it was given before.
    pub(super) fn put(&mut self, query: &Query, answers: Option<Answers>, origin: Option<Origin>) {
        self.builder.put(query);
        self.builder.open = true;
        self.opened = Opened {
            origin,
            answered: answers.map(|answers| Answered::new(query, answers)),
            mark: Mark::default(),
            revision: Some(self.builder.revision()),
        };
    }

    /// Asks for the whole collection again. What is written next is another query than the saved
    /// one that was here.
    pub fn clear_query(&mut self) {
        self.builder.clear();
        self.opened = Opened::default();
    }

    /// Puts the query that `text` writes here (FS-210), which is no saved one. A text that cannot
    /// be read changes nothing.
    pub fn paste_query(&mut self, text: &str) {
        self.builder.paste(text);
        if self.builder.refused().is_empty() {
            self.opened = Opened::default();
        }
    }

    pub(super) const fn mark(&self) -> &Mark {
        &self.opened.mark
    }

    /// Whether another query may take the place of what is written: nothing of the user's would
    /// be lost.
    pub(super) fn gives_way(&self, edition: Edition) -> bool {
        self.opened.revision == Some(self.builder.revision())
            || self.builder.is_blank()
            || (self.origin().is_some() && !self.is_unsaved(edition))
            || (self.read && !self.is_changed(edition) && self.totals_are_kept(edition))
    }

    /// Whether what is to be calculated was calculated, or is nothing.
    fn totals_are_kept(&self, edition: Edition) -> bool {
        let checked = self.builder.checked(edition);
        let written = checked.query.as_ref().map(|query| &query.aggregations);
        let asked = self.totals.asked().map(|(query, _)| &query.aggregations);
        written.is_none_or(Vec::is_empty) || written == asked
    }

    /// The saved query that the written one was opened from or saved as.
    #[must_use]
    pub const fn origin(&self) -> Option<&Origin> {
        self.opened.origin.as_ref()
    }

    pub(super) fn set_origin(&mut self, origin: Option<Origin>) {
        self.opened.origin = origin;
    }

    /// Whether the written query differs from the saved one that it came from.
    #[must_use]
    pub fn is_unsaved(&self, edition: Edition) -> bool {
        let checked = self.builder.checked(edition);
        self.origin().is_some_and(|origin| {
            checked.query.as_ref().is_none_or(|written| {
                let mut same = origin.as_saved(written);
                same.database.clone_from(&origin.query.database);
                same != origin.query || self.reads_elsewhere(written, origin)
            })
        })
    }

    /// Whether `written` reads another database than the query that was saved.
    pub(super) fn reads_elsewhere(&self, written: &Query, origin: &Origin) -> bool {
        let reads = |query: &Query| {
            let named = query.database.clone();
            named.unwrap_or_else(|| self.spot.database.clone())
        };
        reads(written) != reads(&origin.query)
    }

    pub(super) const fn answered(&self) -> Option<&Answered> {
        self.opened.answered.as_ref()
    }

    pub(super) fn new(spot: Spot, this: DatabaseName) -> Self {
        Self {
            builder: Builder::new(spot.clone(), this.clone()),
            opened: Opened::default(),
            runs: Runs::default(),
            totals: Totals::default(),
            automatic: Totals::default(),
            filter: LocalFilter::new(spot.clone(), this.clone()),
            spot,
            this,
            looks: Looks::default(),
            shown: Loaded::default(),
            columns: Arc::default(),
            arranged: Arranged::fresh(),
            revision: 0,
            base: 0,
            loads: 0,
            selected: Arc::default(),
            selected_all: false,
            current: None,
            read: false,
            aim: Aim::More,
            coming: None,
            running: None,
            page_read: ReadAt::default(),
            arriving: Vec::new(),
            arriving_unread: 0,
            refusal: Refusal::default(),
            halted: None,
            not_refreshed: None,
            asks: None,
            known: RefCell::default(),
            written: None,
            below: Below::default(),
            expanding: None,
            tree_revision: 0,
            panels: Panels::default(),
            behind: false,
            leaving: Rows::default(),
        }
    }

    // ----- reading ------------------------------------------------------------------------------

    /// The whole collection, by its names.
    fn plain(&self) -> Source {
        plain_at(&self.spot)
    }

    /// Reads as many pages again as are there, from a new first one (FS-012). What is shown
    /// stays until they have come.
    pub(super) fn refresh(&mut self, engine: &Reader) {
        let by = match &self.aim {
            _ if self.read => self.shown.by.clone(),
            // Nothing was read yet: what the tab was opened for is still what is wanted.
            Aim::Anew { by, .. } => by.clone(),
            Aim::More => self.plain(),
        };
        // A query that was never sent runs now, whatever asks for it (FS-055).
        let run = !self.read && by != self.plain() && by.never_ran();
        self.read_anew(engine, by, self.shown.pages.max(1), run);
    }

    /// Whether nothing was asked for yet: the tab was opened with a query that is written, and
    /// waits for the user.
    pub(super) const fn waits(&self) -> bool {
        !self.read && matches!(self.aim, Aim::More)
    }

    /// Runs the query as it is written (FS-052), when nothing in it is missing or refused, with
    /// the `answers` to what it asks for.
    pub(super) fn run(&mut self, engine: &Reader, edition: Edition, answers: Answers) {
        let checked = self.builder.checked(edition);
        let Some(query) = checked.runnable() else {
            return;
        };
        self.opened.answered = Some(Answered::new(query, answers.clone()));
        // What is calculated is asked for apart.
        let query = Query {
            aggregations: Vec::new(),
            ..query.clone()
        };
        let by = Source::Query(Arc::new(Asked::new(query, answers)));
        self.read_anew(engine, by, 1, true);
    }

    /// Has the counts, sums and averages of the query calculated, as it is written (FS-047).
    pub(super) fn calculate(&mut self, engine: &Reader, edition: Edition, answers: Answers) {
        let checked = self.builder.checked(edition);
        if let Some(query) = checked.runnable().filter(|it| !it.aggregations.is_empty()) {
            self.opened.answered = Some(Answered::new(query, answers.clone()));
            let query = query.clone();
            let record = self.totals.ask(engine, &self.spot, query, answers, true);
            self.calculates(record);
        }
    }

    /// Counts the documents of what is shown, or of the whole collection while nothing is (FS-010).
    /// That is no run of the query. The pages of a query are read at the time of its first one, and
    /// so is their count, so that it is of the rows it stands beside (FS-011): both are of now once
    /// more was changed than is remembered.
    pub(super) fn count_shown(&mut self, engine: &Reader) {
        let plain = self.plain();
        let ((Source::Query(asked), _) | (Source::Listing, Source::Query(asked))) =
            (&self.shown.by, &plain)
        else {
            return;
        };
        let asks = (counted(&asked.query), asked.answers.clone());
        self.totals
            .count(engine, &self.spot, asks, self.shown.time_of_pages());
    }

    /// The count of the written query, with the answers it has, when nothing at all is wrong with
    /// it, it reads this place, and no answer is missing (FS-202).
    pub(super) fn to_count(&self, edition: Edition) -> Option<(Query, Answers)> {
        let checked = self.builder.checked(edition);
        let query = checked.query.as_ref()?;
        if !checked.problems.is_empty() || checked.elsewhere.is_some() {
            return None;
        }
        let answers = if query.parameters.is_empty() {
            Answers::default()
        } else {
            let answered = self.opened.answered.as_ref();
            answered
                .filter(|it| it.to == query.parameters)?
                .answers
                .clone()
        };
        Some((counted(query), answers))
    }

    /// Takes the count `asks` by itself.
    pub(super) fn count_by_itself(&mut self, engine: &Reader, asks: (Query, Answers)) {
        self.automatic.count(engine, &self.spot, asks, None);
    }

    /// The automatic count is let go of: it is on its way for another query than the written one, or
    /// is to be taken again.
    pub(super) fn forget_automatic(&mut self) {
        self.automatic.hide();
    }

    pub(super) const fn is_counting_by_itself(&self) -> bool {
        self.automatic.is_running()
    }

    /// Whether the last automatic count was asked for `asks`.
    pub(super) fn counts_by_itself(&self, asks: &(Query, Answers)) -> bool {
        self.automatic.asked() == Some((&asks.0, &asks.1))
    }

    /// The count of the written query that was taken by itself, while it is of what is written.
    #[must_use]
    pub fn automatic(&self, edition: Edition) -> Option<&Totals> {
        let asks = self.to_count(edition)?;
        self.counts_by_itself(&asks).then_some(&self.automatic)
    }

    /// Whether the written query finds the documents that are shown.
    #[must_use]
    pub fn is_of_the_rows(&self, automatic: &Totals) -> bool {
        automatic
            .asked()
            .is_some_and(|(query, answers)| self.shows_the_rows_of(query, answers))
    }

    pub(super) fn calculate_again(&mut self, engine: &Reader) {
        // A count belongs to the rows only while it is of their query.
        let beside = !self.totals.are_a_run() && self.totals_are_of_the_rows();
        let read_time = self.shown.time_of_pages().filter(|_| beside);
        let record = self.totals.again(engine, &self.spot, read_time);
        self.calculates(record);
    }

    /// The totals were asked for: that is a run too (FS-055), and `record` tells its entry.
    fn calculates(&mut self, record: Option<RunRecord>) {
        if let (Some(record), Some((query, answers))) = (record, self.totals.asked()) {
            let asked = Asked::new(query.clone(), answers.clone());
            asked.runs(record);
            self.runs.sent(Arc::new(asked));
        }
    }

    pub(super) const fn totals_mut(&mut self) -> &mut Totals {
        &mut self.totals
    }

    #[must_use]
    pub const fn totals(&self) -> &Totals {
        &self.totals
    }

    /// Whether the totals are of the query whose documents are shown, or of another one.
    #[must_use]
    pub fn totals_are_of_the_rows(&self) -> bool {
        let Some((query, answers)) = self.totals.asked() else {
            return true;
        };
        self.shows_the_rows_of(query, answers)
    }

    /// Whether the documents that are shown are those of `query` with `answers`.
    fn shows_the_rows_of(&self, query: &Query, answers: &Answers) -> bool {
        // What is calculated, and which fields are returned, change no document.
        let documents = |query: &Query| Query {
            aggregations: Vec::new(),
            projection: None,
            ..query.clone()
        };
        let plain = self.plain();
        let shown = match (&self.shown.by, &plain) {
            (Source::Query(shown), _) | (Source::Listing, Source::Query(shown)) => shown,
            _ => return false,
        };
        documents(&shown.query) == documents(query) && shown.answers == *answers
    }

    fn read_anew(&mut self, engine: &Reader, by: Source, pages: usize, run: bool) {
        // Another query's rows stand as the server gives them.
        let sort = if by == self.shown.by {
            self.shown.sort.clone()
        } else {
            Vec::new()
        };
        let watched = self.shown.watched().clone();
        self.coming = Some(Loaded::from(by.clone(), sort, watched));
        self.aim = Aim::Anew { by, pages, run };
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

    /// Whether [`Collection::previous`] leads to a page.
    #[must_use]
    pub fn has_previous(&self) -> bool {
        self.shown.has_previous()
    }

    /// Takes the last page out of the view, or what arrived of one that was not read to its end,
    /// and returns to the pages before it, from memory (FS-044).
    pub(super) fn previous(&mut self) {
        if self.running.is_some() || !self.has_previous() {
            return;
        }
        if self.shown.is_partly_read() {
            self.shown.unread_coming = 0;
        } else {
            self.shown.back_a_page();
        }
        // What was said of the page, or asked before it, goes with it.
        self.aim = Aim::More;
        self.halted = None;
        self.refusal = Refusal::default();
        self.asks = None;
        self.keep_whole_pages();
    }

    /// Asks once more for what a read that was refused, stopped or not agreed to was for.
    pub(super) fn again(&mut self, engine: &Reader) {
        match self.aim.clone() {
            _ if self.running.is_some() => {}
            Aim::Anew { by, pages, run } => self.read_anew(engine, by, pages, run),
            // Where the next page begins is not known: only a new first page leads on.
            Aim::More if self.shown.next.is_none() => self.refresh(engine),
            Aim::More => self.more(engine),
        }
    }

    pub(super) fn stop(&mut self) {
        // What waits for an answer is taken back with its question.
        let waited = self.asks.take().is_some();
        if self.running.take().is_some() || waited {
            self.halt(Halted::stopped);
        }
    }

    pub(super) fn set_show_missing(&mut self, engine: &Reader, show: bool) {
        if self.shown.is_listing() != show || !self.read {
            let by = if show { Source::Listing } else { self.plain() };
            self.read_anew(engine, by, 1, false);
        }
    }

    pub(super) fn answer(&mut self, engine: &Reader, go_on: bool) {
        let Some(asks) = self.asks.take() else {
            self.answer_below(engine, go_on);
            return;
        };
        if go_on {
            self.reading_mut().confirmed = Some(asks);
            self.send(engine);
        } else {
            self.halt(Halted::declined);
        }
    }

    /// The tree is drawn anew: something below its documents changed.
    const fn redraw_tree(&mut self) {
        self.tree_revision = self.tree_revision.wrapping_add(1);
    }

    /// Counts the changes of what the tree has loaded below the documents.
    #[must_use]
    pub const fn tree_revision(&self) -> u64 {
        self.tree_revision
    }

    /// What the tree has loaded below the documents.
    #[must_use]
    pub fn children(&self) -> LoadedChildren {
        self.below.shown(&self.tops(self.below.paths()))
    }

    /// Where the documents that `paths` go through stand among the rows. In a collection group
    /// each part of a path can be there.
    fn tops<'a>(&self, paths: impl Iterator<Item = &'a str>) -> Tops<'a> {
        let mut tops = tops_of(paths);
        // Most rows are told apart by their ID, without the path of each being made.
        let id_of = |path: &'a str| path.rsplit('/').next().unwrap_or_default();
        let ids: HashSet<&str> = tops.keys().copied().map(id_of).collect();
        if ids.is_empty() {
            return tops;
        }
        for (at, row) in self.shown.rows.iter().enumerate() {
            if !ids.contains(row.id.rsplit('/').next().unwrap_or_default()) {
                continue;
            }
            let spot = self.shown.spot_of(&self.spot, row);
            if let Some(places) = spot.path().and_then(|path| tops.get_mut(path)) {
                places.push(at);
            }
        }
        tops
    }

    /// Whether something is being loaded below the documents.
    #[must_use]
    pub const fn is_loading_below(&self) -> bool {
        self.below.is_busy() || self.expanding.is_some()
    }

    /// The document at `spot`, when the tree has loaded it below one of these.
    pub(super) fn found_below(&self, spot: &Spot) -> Option<&DataRow> {
        let same = spot.connection == self.spot.connection && spot.database == self.spot.database;
        let found = self.below.found(spot.path().filter(|_| same)?)?;
        Some(found)
    }

    /// Whether what arrives is shown as it comes: all but a refresh, which takes the place of
    /// what is there once it is whole (FS-012).
    const fn streams(&self) -> bool {
        match self.aim {
            // Once a part of it is shown, the rest follows.
            Aim::Anew { run, .. } => run || !self.read || self.coming.is_none(),
            Aim::More => true,
        }
    }

    /// Ends a read that brought nothing, or not all: what is shown stays, and `how` says so.
    fn halt(&mut self, how: impl FnOnce(String) -> Halted) {
        let partly = self.coming.take().is_none() && self.shown.is_partly_read();
        self.arriving.clear();
        self.arriving_unread = 0;
        let (listed, read) = (self.shown.is_listing(), self.read);
        let to_listing = |by: &Source| matches!(by, Source::Listing);
        let what = match &self.aim {
            _ if partly => tr!("Not all documents were read. What arrived is shown."),
            Aim::Anew { run: true, .. } if read => {
                tr!("The query was not run: what is shown is from before.")
            }
            Aim::Anew { run: true, .. } => tr!("The query was not run."),
            _ if !read => tr!("The documents were not read."),
            Aim::Anew { by, .. } if to_listing(by) != listed => {
                if to_listing(by) {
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
        let refresh = read
            && !partly
            && matches!(&self.aim, Aim::Anew { by, run: false, .. } if *by == self.shown.by);
        let halted = Some(how(what).with(std::mem::take(&mut self.refusal)));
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
        self.refusal = Refusal::default();
        self.asks = None;
        self.arriving.clear();
        self.arriving_unread = 0;
        if self.coming.is_none() {
            self.drop_partial_page();
        }
        let connection = self.spot.connection.clone();
        let database = Some(self.spot.database.clone());
        let path = self.spot.path().unwrap_or_default();
        let into = self.reading();
        let (loaded, next, confirmed) = (into.loaded, into.next.clone(), into.confirmed);
        let run = matches!(self.aim, Aim::Anew { run: true, .. });
        let mut runs = None;
        self.running = Some(match &into.by {
            Source::Listing => {
                let params = DocumentsListParams {
                    connection,
                    database,
                    collection: path.to_owned(),
                    page_size: engine.page_size(),
                    page_token: next,
                    show_missing: true,
                    loaded,
                };
                let running = engine.call_confirming::<ListDocuments>(params, confirmed);
                Reading::Listing(running)
            }
            Source::Query(asked) => {
                let params = QueryParams {
                    connection,
                    database,
                    query: write_query(&asked.query, Style::Compact).into(),
                    answers: given(&asked.answers),
                    place: Default::default(),
                    page_size: engine.page_size(),
                    loaded,
                    read_time: into.time_of_pages().filter(|_| next.is_some()),
                    after: next,
                    record_history: run,
                };
                let running = engine.call_confirming::<RunQuery>(params, confirmed);
                if run && let Some(record) = running.history() {
                    asked.runs(record);
                    runs = Some(Arc::clone(asked));
                }
                self.page_read = ReadAt::default();
                Reading::Query(running)
            }
        });
        if let Some(asked) = runs {
            self.runs.sent(asked);
        }
    }

    /// Takes the rows of a page that was not read to its end out again: it is read anew.
    fn drop_partial_page(&mut self) {
        if self.shown.is_partly_read() {
            self.shown.unread_coming = 0;
            self.keep_whole_pages();
        }
    }

    /// Takes out the rows after the last whole page, and what named one of them.
    fn keep_whole_pages(&mut self) {
        let whole = self.shown.whole;
        self.shown.rows.truncate(whole);
        let missing = self.shown.missing.partition_point(|at| *at < whole);
        self.shown.missing.truncate(missing);
        self.retain_selected(|at| at < whole);
        self.current = self.current.filter(|at| *at < whole);
        let gone = |step: &TreeStep| matches!(step, TreeStep::Row(at) if *at >= whole);
        let is_gone = |path: &NodePath| path.0.first().is_some_and(gone);
        self.looks.open.retain(|path| !is_gone(path));
        // What the tree loaded below them goes too: they come again at other places, and what was
        // changed there meanwhile is read then.
        self.expanding = self.expanding.take().filter(|it| !is_gone(it.root()));
        if self.below.paths().next().is_some() {
            let homeless = self.below.homeless(&self.tops(self.below.paths()));
            self.below.forget(&homeless);
            self.redraw_tree();
        }
        self.looks.json.prepared = Prepared::default();
        self.looks.json.matches.clear();
        self.written = None;
        self.show();
    }

    /// Takes in what arrived. Whether a page was read, once, when one ended.
    pub(super) fn follow(&mut self, engine: &Reader) -> Option<bool> {
        let left = self.leaving.len().saturating_sub(LET_GO_AT_ONCE);
        self.leaving.truncate(left);
        let calculated = self.totals.follow(&self.this) | self.automatic.follow(&self.this);
        let calculated = calculated.then_some(false);
        self.follow_documents(engine).or(calculated)
    }

    fn follow_documents(&mut self, engine: &Reader) -> Option<bool> {
        self.behind = false;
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
        if self.running.is_none() {
            if self.make_good() {
                self.show();
            }
            self.agree();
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
            // Streamed: the end of its first page settles the widths of the columns.
            self.show_more(self.shown.pages == 1 && matches!(self.aim, Aim::Anew { .. }));
            return;
        };
        if coming.pages < wanted && coming.next.is_some() && self.halted.is_none() {
            self.coming = Some(coming);
            self.send(engine);
            return;
        }
        self.replace(coming);
        self.show_more(true);
    }

    /// Puts `coming` in the place of what is shown.
    fn replace(&mut self, coming: Loaded) {
        // Many take longer to be let go of than a frame has.
        self.leaving = std::mem::replace(&mut self.shown, coming).rows;
        self.not_refreshed = self.shown.unheard.then(Halted::change_not_read);
        self.selected = Arc::default();
        self.selected_all = false;
        self.current = None;
        self.looks.open.clear();
        self.below = Below::default();
        self.expanding = None;
        // The text of documents that are gone goes with them; the view writes it again.
        self.looks.json.prepared = Prepared::default();
        self.looks.json.matches.clear();
        self.written = None;
        self.base = self.revision.wrapping_add(1);
        self.loads = self.loads.wrapping_add(1);
    }

    /// Shows what has arrived of the page on its way (FS-052).
    pub(super) fn show_arrived(&mut self) {
        if (self.arriving.is_empty() && self.arriving_unread == 0) || !self.streams() {
            return;
        }
        let anew = self.coming.take();
        let first = anew.is_some();
        if let Some(coming) = anew {
            self.replace(coming);
        }
        let arrived = std::mem::take(&mut self.arriving);
        self.take_rows(arrived.into_iter().map(|row| (row, false)).collect());
        // Told with the rows, so that no part of a page is shown as if it were all of it.
        let unread = std::mem::take(&mut self.arriving_unread);
        self.shown.unread_coming = self.shown.unread_coming.saturating_add(unread);
        self.show_more(first);
    }

    /// Adds `rows` to those that the page on its way is of.
    fn take_rows(&mut self, rows: Vec<(DataRow, bool)>) {
        let lens = Lens {
            filter: &self.filter,
            spot: &self.spot,
            this: &self.this,
        };
        let into = self.coming.as_mut().unwrap_or(&mut self.shown);
        let rows = into.with_changes(rows, lens);
        into.append(rows, lens);
    }

    /// Takes in what is there of a page, or a part when it is much: the rest waits for the next
    /// call ([`Collection::is_behind`]).
    fn follow_query(&mut self) -> Option<bool> {
        let (mut parts, mut bytes) = (0_usize, 0_usize);
        loop {
            if parts >= TAKEN_AT_ONCE || bytes >= TAKEN_BYTES {
                self.behind = true;
                self.show_arrived();
                return None;
            }
            let Some(Reading::Query(running)) = &mut self.running else {
                return None;
            };
            let Some(step) = running.step() else {
                self.show_arrived();
                return None;
            };
            match step {
                Step::Part(part) => {
                    parts = parts.saturating_add(1);
                    bytes = bytes.saturating_add(part.len());
                    self.take_part(&part);
                }
                Step::Ended(result) => {
                    self.running = None;
                    return Some(self.take_page(result));
                }
            }
        }
    }

    /// A part of a page: `{"document": …}`, `{"unread": 1}` in the place of one that cannot be read,
    /// or what the server said to a refusal.
    pub(super) fn take_part(&mut self, part: &str) {
        let Some(json) = part_of(part) else {
            self.arriving_unread = self.arriving_unread.saturating_add(1);
            return;
        };
        if let Some(refusal) = refusal_in(&json) {
            self.refusal = refusal;
            return;
        }
        // One that is no document counts as one that cannot be read, whatever it is.
        let document = member(&json, wire!("document"))
            .and_then(|json| rows::document(&write(json, Style::Compact), &self.this));
        match document {
            Some(document) => {
                let whole_path = self.is_group_coming();
                let mut row = rows::row(document, whole_path, Some(&self.page_read));
                let query = self.reading().query();
                if query.and_then(Query::projected_fields).is_some() {
                    rows::in_part(&mut row);
                }
                self.arriving.push(row);
            }
            None => self.arriving_unread = self.arriving_unread.saturating_add(1),
        }
    }

    fn take_page(&mut self, result: Result<PageOutput, Error>) -> bool {
        self.show_arrived();
        let output = match result {
            Ok(output) => output,
            Err(error) => return self.fail(&error),
        };
        let unknown = wire!("firestore.next_page_unknown");
        if output
            .error
            .as_ref()
            .is_some_and(|error| error.code == unknown)
        {
            // The page is whole: it is shown, and takes the place of what a refresh replaces.
            self.halted = Some(Halted::next_page_unknown());
        } else if let Some(error) = output.error {
            self.refusal = Refusal::of(&error);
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
            let refusal = std::mem::take(&mut self.refusal);
            self.halted = Some(Halted {
                report,
                ..Halted::stopped_by_server(String::new(), String::new()).with(refusal)
            });
        }
        let arrived = std::mem::take(&mut self.arriving);
        let unread = std::mem::take(&mut self.arriving_unread);
        self.take_rows(arrived.into_iter().map(|row| (row, false)).collect());
        let page_read = self.page_read.clone();
        let into = self.reading_mut();
        // A later page can have been asked for without the time of the first.
        let apart = into.pages > 0
            && into.first_read_time.is_some()
            && into.time_of_pages().is_none()
            && output.read_time != into.first_read_time;
        if into.pages == 0 {
            into.first_read_time = output.first_read_time;
        }
        into.end_page();
        // Each came in its place; the page's own count is never above theirs.
        let unread = unread.saturating_add(std::mem::take(&mut into.unread_coming));
        into.unread = into.unread.saturating_add(unread.max(output.unread));
        into.loaded = output.loaded;
        into.next = output.next;
        into.more = if output.more_may_follow {
            More::MayExist
        } else {
            More::None
        };
        let read = output.read_time.as_deref();
        if let Some(read) = read.and_then(|it| Timestamp::parse_rfc3339(it).ok()) {
            page_read.is(read);
        }
        let is_by_read = |key: &SortKey| match &key.column {
            ColumnKey::Metadata(name) => name == rows::READ_TIME,
            _ => false,
        };
        let by_read = into.sort.iter().any(is_by_read);
        into.read_time = output.read_time;
        into.spans_two_times |= output.spans_two_times || apart;
        if by_read {
            // They came before it was known.
            self.reorder();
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
        let lost = output.entries.len().saturating_sub(found.len());
        let lost = u64::try_from(lost).unwrap_or(u64::MAX);
        self.take_rows(found);
        let into = self.reading_mut();
        into.end_page();
        into.unread = into
            .unread
            .saturating_add(lost)
            .saturating_add(output.unread);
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
            let query = self.is_run() || matches!(self.reading().by, Source::Query(_));
            self.halt(|what| {
                let how = if query {
                    Halted::refused_query
                } else {
                    Halted::refused
                };
                how(error, &what, Sought::Page)
            });
        }
        false
    }

    /// Shows the rows after some of them changed, went or came in between.
    fn show(&mut self) {
        self.read = true;
        self.shown.recount();
        self.name_columns(false);
        self.reorder();
    }

    /// Shows the rows after some came at the end, or all of them `anew`.
    fn show_more(&mut self, anew: bool) {
        self.read = true;
        self.name_columns(anew);
        self.revision = self.revision.wrapping_add(1);
    }

    /// The columns the loaded rows have. The widths follow the first page (UX-201).
    fn name_columns(&mut self, anew: bool) {
        let known: HashMap<&ColumnKey, usize> = self
            .columns
            .iter()
            .filter(|_| !anew)
            .map(|column| (&column.key, column.characters))
            .collect();
        // The column of the IDs makes room for a mark: it says what became of a document.
        let is_marked = self.marks() != Marks::default();
        let characters = |key: &ColumnKey, new: usize| match known.get(key).copied() {
            Some(known) if is_marked && *key == ColumnKey::Id => known.max(new),
            Some(known) => known,
            None => new,
        };
        let columns = self.shown.tally.columns(characters);
        if columns != *self.columns {
            self.columns = Arc::new(columns);
            self.arranged.arrange(&self.columns);
        }
    }

    /// Orders and filters the rows anew, those too that are to take their place.
    fn reorder(&mut self) {
        let lens = Lens {
            filter: &self.filter,
            spot: &self.spot,
            this: &self.this,
        };
        self.shown.reorder(lens);
        if let Some(coming) = &mut self.coming {
            coming.reorder(lens);
        }
        if let Some(passes) = self.shown.passes.clone() {
            self.retain_selected(|row| passes.contains(&row));
            self.current = self.current.filter(|row| passes.contains(row));
        }
        self.revision = self.revision.wrapping_add(1);
        self.base = self.revision;
    }

    // ----- looking ------------------------------------------------------------------------------

    /// Orders the loaded rows by the column named `name`, or as they were read without one
    /// (UX-103). Reads nothing.
    pub fn sort_loaded(&mut self, by: Option<(&str, bool)>) {
        let sort: Vec<SortKey> = by
            .and_then(|(name, descending)| {
                let column = self.columns.iter().find(|column| column.name() == name)?;
                Some(SortKey {
                    column: column.key.clone(),
                    descending,
                })
            })
            .into_iter()
            .collect();
        self.sort_by(sort);
    }

    /// Has the column named `name` order the rows after those that do already, or in its place
    /// among them; without a direction it is taken out of the order (UX-202). Reads nothing.
    pub fn sort_loaded_too(&mut self, name: &str, descending: Option<bool>) {
        let Some(column) = self.columns.iter().find(|column| column.name() == name) else {
            return;
        };
        let mut sort = self.shown.sort.clone();
        let known = sort.iter_mut().find(|key| key.column == column.key);
        let is_known = known.is_some();
        match (known, descending) {
            (Some(key), Some(descending)) => key.descending = descending,
            (Some(_), None) => sort.retain(|key| key.column != column.key),
            (None, Some(descending)) => sort.push(SortKey {
                column: column.key.clone(),
                descending,
            }),
            (None, None) => return,
        }
        if !is_known && sort.len() > MAX_SORT_KEYS {
            return;
        }
        self.sort_by(sort);
    }

    /// Why no further column can be added to the order of the loaded rows.
    #[must_use]
    pub fn why_not_sorted_too(&self) -> Option<String> {
        (self.shown.sort.len() >= MAX_SORT_KEYS).then(|| {
            tr!(
                one: "Rows are sorted by at most {count} column.",
                other: "Rows are sorted by at most {count} columns.",
                count = MAX_SORT_KEYS
            )
        })
    }

    pub(super) fn sort_by(&mut self, sort: Vec<SortKey>) {
        // Those that come in the place of these are to stand in the same order.
        if let Some(coming) = &mut self.coming
            && (coming.by == self.shown.by || !self.read)
        {
            coming.sort.clone_from(&sort);
        }
        self.shown.sort = sort;
        self.reorder();
    }

    #[must_use]
    pub const fn filter(&self) -> &LocalFilter {
        &self.filter
    }

    /// Changes the local filter of a database of `edition`, whose values are shown as `display`
    /// says, and shows what passes. Reads nothing (FS-053).
    pub fn change_filter<T>(
        &mut self,
        how: impl FnOnce(&mut LocalFilter) -> T,
        display: (DisplaySettings, SystemTime),
        edition: Edition,
    ) -> T {
        let changed = how(&mut self.filter);
        self.filter.show_as(display.0, display.1, edition);
        self.reorder();
        changed
    }

    /// The rows the local filter lets through, as places in [`Collection::rows`]; none while
    /// nothing is filtered.
    #[must_use]
    pub const fn passes(&self) -> Option<&List<usize>> {
        self.shown.passes.as_ref()
    }

    /// The fields that conditions of the local filter are on and the query did not ask for, so
    /// that no row can meet those conditions.
    #[must_use]
    pub fn filter_misses(&self) -> Vec<String> {
        let asked = self.shown.query().and_then(Query::projected_fields);
        self.filter.misses(asked)
    }

    /// How many of the loaded rows are shown, while they are filtered. Those that were deleted
    /// since are not counted as loaded (FS-205).
    #[must_use]
    pub fn filtered(&self) -> Option<String> {
        let shown = self.shown.passes.as_ref()?.len();
        let total = self.shown.rows.len();
        Some(tr!(
            "{shown} of {total} loaded rows",
            shown = number(shown.saturating_sub(self.shown.gone_passing)),
            total = number(total.saturating_sub(self.marks().deleted))
        ))
    }

    /// The query with the conditions of the local filter added, or why it cannot be run.
    pub fn with_filter(&self, edition: Edition) -> Result<Query, String> {
        let checked = self.builder.checked(edition);
        let query = self.filter.added_to(checked.runnable())?;
        match self.builder.refuses(&query, edition) {
            Some(reason) => Err(reason),
            None => Ok(query),
        }
    }

    /// Has the server answer what the local filter shows: its conditions go to the query, which
    /// is then run (FS-053). Whether they could.
    pub(super) fn take_filter(&mut self, edition: Edition) -> bool {
        let Ok(query) = self.with_filter(edition) else {
            return false;
        };
        self.filter.clear();
        self.reorder();
        self.builder.put(&query);
        true
    }

    /// Adds a condition on the column `key` to the query that is written, for the user to fill in
    /// and run (UX-205), or says why it cannot be written there.
    pub fn filter_by(&mut self, key: &ColumnKey, edition: Edition) -> Result<(), String> {
        if let Some(why) = self.why_not_filtered(key, edition) {
            return Err(why);
        }
        let column = self.columns.iter().find(|column| column.key == *key);
        let kind = column.and_then(|column| column.kind);
        self.builder.set_mode(Mode::Parts, edition);
        self.builder.add_condition(key, kind);
        self.builder.open = true;
        self.looks.runs = false;
        Ok(())
    }

    /// The query that is written, starting just after the document at `spot`, whose fields `row`
    /// holds: the orders that a page is read with are the user's own there (FS-207). Or why it
    /// cannot start there.
    pub fn starting_after(
        &self,
        spot: &Spot,
        row: &DataRow,
        edition: Edition,
    ) -> Result<Query, String> {
        self.starting_after_fields(spot, row.fields.clone(), edition)
    }

    /// The same, of a document of which these `fields` are known.
    pub(super) fn starting_after_fields(
        &self,
        spot: &Spot,
        fields: Map,
        edition: Edition,
    ) -> Result<Query, String> {
        let checked = self.builder.checked(edition);
        let Some(query) = checked.runnable() else {
            return Err(tr!(
                "The query that is written cannot be run. Finish it or clear it first."
            ));
        };
        let Some(Ok(path)) = spot.path().map(DocumentPath::parse) else {
            return Err(tr!("The path of the document cannot be read."));
        };
        let document = Document {
            path,
            fields,
            create_time: None,
            update_time: None,
        };
        let mut query = query.clone();
        if start_after_document(&mut query, &document, &self.this).is_err() {
            return Err(tr!(
                "What is loaded of the document lacks a field that the query orders by."
            ));
        }
        match self.builder.refuses(&query, edition) {
            Some(reason) => Err(reason),
            None => Ok(query),
        }
    }

    /// Writes `query` in the place of the one that is written, in view, for the user to run.
    pub fn write_query(&mut self, query: &Query) {
        self.builder.put(query);
        self.builder.open = true;
        self.looks.runs = false;
    }

    /// Why no condition on the column `key` can be added to the query that is written.
    #[must_use]
    pub fn why_not_filtered(&self, key: &ColumnKey, edition: Edition) -> Option<String> {
        if matches!(key, ColumnKey::Metadata(_)) {
            return Some(tr!("A query has no condition on this column."));
        }
        let json = self.builder.mode() == Mode::Json;
        json.then(|| self.builder.held_in(edition)).flatten()
    }

    /// The query that is written, ordered by the columns of `keys` before any order it has, or why
    /// it cannot be run so (UX-103).
    pub fn with_order(&self, keys: &[SortKey], edition: Edition) -> Result<Query, String> {
        let order = |key: &SortKey| {
            let field = match &key.column {
                ColumnKey::Id => FieldPath::of(DOCUMENT_NAME)?,
                ColumnKey::Field(path) => path.clone(),
                ColumnKey::Metadata(_) => return None,
            };
            let direction = if key.descending {
                Direction::Descending
            } else {
                Direction::Ascending
            };
            Some(Order { field, direction })
        };
        let orders: Option<Vec<Order>> = keys.iter().map(order).collect();
        let Some(mut orders) = orders else {
            return Err(if keys.len() > 1 {
                tr!("The server cannot order by one of these columns.")
            } else {
                tr!("The server cannot order by this column.")
            });
        };
        let checked = self.builder.checked(edition);
        let Some(query) = checked.runnable() else {
            return Err(tr!(
                "The query that is written cannot be run. Finish it or clear it first."
            ));
        };
        if query.start_at.is_some() || query.end_at.is_some() {
            return Err(tr!(
                "The query starts or ends at values of the order it has. Change the order in the \
                 query itself."
            ));
        }
        let mut query = query.clone();
        let is_new = |order: &Order| !orders.iter().any(|new| new.field == order.field);
        query.orders.retain(is_new);
        orders.append(&mut query.orders);
        query.orders = orders;
        match self.builder.refuses(&query, edition) {
            Some(reason) => Err(reason),
            None => Ok(query),
        }
    }

    /// Has the server order the documents: the order goes to the query that is written, which is
    /// shown and then run (UX-103). Whether it could.
    pub(super) fn take_order(&mut self, keys: &[SortKey], edition: Edition) -> bool {
        let Ok(query) = self.with_order(keys, edition) else {
            return false;
        };
        self.builder.put(&query);
        self.builder.open = true;
        self.looks.runs = false;
        // The rows are to stand as the server gives them, whether or not it was asked for the
        // same order before.
        self.sort_loaded(None);
        true
    }

    /// The columns that the server ordered the rows by, and whether downwards; none while they are
    /// in an order of FireCraft's own.
    #[must_use]
    pub fn server_sort(&self) -> Vec<(String, bool)> {
        if !self.shown.sort.is_empty() {
            return Vec::new();
        }
        let orders = self.shown.query().map(|query| query.orders.as_slice());
        let orders = orders.unwrap_or_default().iter();
        let named = orders.filter_map(|order| {
            let key = if is_document_name(&order.field) {
                ColumnKey::Id
            } else {
                ColumnKey::Field(order.field.clone())
            };
            let column = self.columns.iter().find(|column| column.key == key)?;
            Some((column.name(), order.direction == Direction::Descending))
        });
        named.collect()
    }

    /// Selects the rows at `places` of the order shown; `current` is the one the details show.
    pub fn select(&mut self, places: impl IntoIterator<Item = usize>, current: Option<usize>) {
        self.select_as(places, current, false);
    }

    /// The same, where `all` says that the rows were not picked but selected all at once.
    pub fn select_as(
        &mut self,
        places: impl IntoIterator<Item = usize>,
        current: Option<usize>,
        all: bool,
    ) {
        let row = |place: usize| self.shown.ordered.row_at(place);
        let selected = places.into_iter().filter_map(row).collect();
        let current = current.and_then(row);
        self.select_rows(Arc::new(selected), current, all);
    }

    /// The same by the rows themselves, as places in [`Collection::rows`].
    pub fn select_rows(
        &mut self,
        selected: Arc<BTreeSet<usize>>,
        current: Option<usize>,
        all: bool,
    ) {
        self.selected = selected;
        self.selected_all = all;
        self.current = current;
    }

    fn retain_selected(&mut self, stays: impl Fn(usize) -> bool) {
        if !self.selected.iter().all(|at| stays(*at)) {
            Arc::make_mut(&mut self.selected).retain(|at| stays(*at));
        }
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
    pub const fn rows(&self) -> &Rows {
        &self.shown.rows
    }

    /// The rows in the order they are shown, as places in [`Collection::rows`].
    #[must_use]
    pub const fn order(&self) -> &Ordered {
        &self.shown.ordered
    }

    /// The revision since which nothing happened to the rows, their order and what is filtered but
    /// that rows came after those there were.
    #[must_use]
    pub const fn grows_since(&self) -> u64 {
        self.base
    }

    /// Which load the rows are of: another after a run or a refresh, with which every selection
    /// ends (UX-207), and the same after a further page and after a change of a document.
    #[must_use]
    pub const fn loads(&self) -> u64 {
        self.loads
    }

    /// How many of the loaded rows a change left marked (FS-205).
    #[must_use]
    pub const fn marks(&self) -> Marks {
        self.shown.tally.marks()
    }

    /// How many of the rows that are shown are documents, not only paths.
    #[must_use]
    pub fn documents_shown(&self) -> usize {
        let shown = self.shown.ordered.len();
        shown.saturating_sub(self.shown.missing_shown)
    }

    /// The most characters an ID has.
    #[must_use]
    pub const fn widest_id(&self) -> usize {
        self.shown.tally.widest_id()
    }

    /// The first row that has a value in the column `key`.
    #[must_use]
    pub fn first_with(&self, key: &ColumnKey) -> usize {
        let path = key.field();
        path.map_or(0, |path| self.shown.tally.since_path(path))
    }

    /// Where the document at `spot` is shown, which was last `seen` there. Only rows that came
    /// since then are looked through.
    pub fn place_of(&self, spot: &Spot, seen: &mut Sighting) -> Option<usize> {
        self.shown.ordered.place_of(self.seen_at(spot, seen)?)
    }

    /// The nodes of the tree that the document at `spot` is: one of these, and those that were
    /// loaded below them. They need not be shown. `seen` is as for [`Self::place_of`].
    pub fn nodes_of(&self, spot: &Spot, seen: &mut Sighting) -> Vec<NodePath> {
        let top = self.seen_at(spot, seen).map(NodePath::row);
        // Only the rows of a collection group are below each other.
        if top.is_some() && !self.shown.is_group() {
            return Vec::from_iter(top);
        }
        let same = spot.connection == self.spot.connection && spot.database == self.spot.database;
        match spot.path().filter(|_| same) {
            Some(path) if self.below.paths().next().is_some() => {
                let tops = self.tops(std::iter::once(path));
                self.below.nodes_of(path, &tops)
            }
            _ => Vec::from_iter(top),
        }
    }

    fn seen_at(&self, spot: &Spot, seen: &mut Sighting) -> Option<usize> {
        if seen.reached.base != self.base {
            *seen = Sighting {
                reached: Reached {
                    base: self.base,
                    rows: 0,
                },
                row: None,
            };
        }
        if seen.row.is_none() {
            // Most rows are told apart by their ID, without the path of each being made.
            let path = spot.path().unwrap_or_default();
            let from = seen.reached.rows;
            let rows = (from..).zip(self.shown.rows.iter_from(from));
            let mut rows = rows.filter(|(_, row)| path.ends_with(row.id.as_str()));
            let found = rows.find(|(_, row)| self.shown.spot_of(&self.spot, row) == *spot);
            seen.row = found.map(|(at, _)| at);
        }
        seen.reached.rows = self.shown.rows.len();
        seen.row
    }

    /// Every column the loaded rows have, hidden ones included, in the order they were found.
    #[must_use]
    pub const fn columns(&self) -> &Arc<Vec<Column>> {
        &self.columns
    }

    /// The rows that are paths without a document.
    #[must_use]
    pub const fn missing(&self) -> &List<usize> {
        &self.shown.missing
    }

    #[must_use]
    pub const fn shows_missing(&self) -> bool {
        self.shown.is_listing()
    }

    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// The columns that the loaded rows are sorted by here, first the one that counts most, and
    /// whether downwards (UX-202).
    #[must_use]
    pub fn sort(&self) -> Vec<(String, bool)> {
        let keys = self.shown.sort.iter().filter_map(|key| {
            let mut columns = self.columns.iter();
            let column = columns.find(|column| column.key == key.column)?;
            Some((column.name(), key.descending))
        });
        keys.collect()
    }

    /// The same, as it is kept.
    #[must_use]
    pub fn sort_keys(&self) -> &[SortKey] {
        &self.shown.sort
    }

    /// What in the order is FireCraft's own (UX-202).
    #[must_use]
    pub fn sort_notes(&self) -> Vec<String> {
        self.shown.sort_notes()
    }

    /// The selected rows, as places in [`Collection::rows`].
    #[must_use]
    pub const fn selected(&self) -> &Arc<BTreeSet<usize>> {
        &self.selected
    }

    /// How many of the selected rows that are shown are paths without a document.
    #[must_use]
    pub fn selected_missing(&self) -> usize {
        let missing = self.shown.missing.iter();
        let selected = missing.filter(|at| self.selected.contains(at));
        selected
            .filter(|at| self.shown.ordered.place_of(**at).is_some())
            .count()
    }

    /// Whether the selected rows were selected all at once, not picked.
    #[must_use]
    pub fn is_all_selected(&self) -> bool {
        self.selected_all && !self.selected.is_empty()
    }

    /// Why nothing is done with everything that is loaded: documents of it cannot be read, and
    /// would be left out in silence (SEC-061). None while each was read. What is done with rows
    /// that the user picked goes on.
    #[must_use]
    pub fn why_not_all(&self) -> Option<String> {
        // Only the tree and the panels show what is below the documents.
        let below = match self.looks.view {
            DataView::Tree | DataView::Panels => self.below.unread(),
            DataView::Table | DataView::Json => 0,
        };
        not_all(self.unread().saturating_add(below))
    }

    /// How the documents at `spots`, for which something is offered now, were chosen. The rows that
    /// were selected all at once stand for everything, one row alone included. In the tree and the
    /// JSON view one document is the one that was pointed at.
    #[must_use]
    pub fn among(&self, spots: &[Spot]) -> Among {
        let there = |at: &&usize| !self.missing().contains(at);
        let selected = self.selected.iter().filter(there);
        let all = self.is_all_selected()
            && (spots.len() > 1
                || self.looks.view == DataView::Table
                    && selected
                        .filter_map(|at| self.spot_of(*at))
                        .eq(spots.iter().cloned()));
        if all {
            Among::AllSelected
        } else {
            Among::Picked
        }
    }

    /// Whether every document of the result is loaded and was read, so that the rows are all of it.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.shown.more == More::None && self.unread() == 0
    }

    /// Why nothing is done with the selected rows: they stand for everything
    /// ([`Collection::why_not_all`]).
    #[must_use]
    pub fn why_not_selected(&self) -> Option<String> {
        self.why_not_all().filter(|_| self.is_all_selected())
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
        Some(self.spot_of_row(self.shown.rows.get(row)?))
    }

    /// Where the document of `row` is, which a view shows: the row itself says which it is, and its
    /// place may be that of another by now.
    #[must_use]
    pub fn spot_of_row(&self, row: &DataRow) -> Spot {
        self.shown.spot_of(&self.spot, row)
    }

    /// Whether the rows are of every collection with this ID, named by their paths (FS-046).
    #[must_use]
    pub fn is_group(&self) -> bool {
        self.shown.is_group()
    }

    fn is_group_coming(&self) -> bool {
        self.reading().is_group()
    }

    /// Whether the documents hold only the fields that were asked for (FS-045).
    #[must_use]
    pub fn is_partial(&self) -> bool {
        let query = self.shown.query();
        query.is_some_and(|query| query.projected_fields().is_some())
    }

    /// The query that the rows are of; none for a listing.
    #[must_use]
    pub fn query(&self) -> Option<&Query> {
        self.shown.query()
    }

    /// Whether the read that is running, or was the last, is a query that the user ran.
    #[must_use]
    pub const fn is_run(&self) -> bool {
        matches!(self.aim, Aim::Anew { run: true, .. })
    }

    /// The query that is written differs from the one whose rows are shown.
    #[must_use]
    pub fn is_changed(&self, edition: Edition) -> bool {
        self.differs(&self.shown.by, edition)
    }

    /// The query that is written differs from the one that was run last, whether or not its rows
    /// have come: running anything runs what was written since too.
    #[must_use]
    pub fn is_unrun(&self, edition: Edition) -> bool {
        match &self.aim {
            Aim::Anew { by, .. } => self.differs(by, edition),
            Aim::More => self.is_changed(edition),
        }
    }

    /// Whether the query that is written is another than the one that `run` read.
    fn differs(&self, run: &Source, edition: Edition) -> bool {
        let checked = self.builder.checked(edition);
        // What is calculated changes no document that is shown.
        let written = checked.query.as_ref().map(|query| Query {
            aggregations: Vec::new(),
            ..query.clone()
        });
        let run = match run {
            Source::Query(asked) => Some(asked),
            Source::Listing => None,
        };
        match (written, run) {
            // What was answered belongs to the run, and is asked for anew by the next.
            (Some(written), Some(run)) => written != run.query,
            // A listing shows the whole collection too.
            (Some(written), None) => {
                collection_at(&self.spot).is_none_or(|target| written != Query::new(target))
            }
            (None, _) => true,
        }
    }

    /// The fields of the loaded documents, for completing one that is typed (FS-054).
    #[must_use]
    pub fn known_fields(&self) -> Rc<Vec<Known>> {
        let mut known = self.known.borrow_mut();
        let known = &mut *known;
        if known.reached.base != self.base {
            *known = KnownSoFar::default();
        }
        let mut is_new = false;
        for row in self.shown.rows.iter_from(known.reached.rows) {
            is_new |= known.fields.read(row);
        }
        known.reached = self.reached();
        if is_new {
            known.list = Rc::new(known.fields.list());
        }
        known.list.clone()
    }

    const fn reached(&self) -> Reached {
        Reached {
            base: self.base,
            rows: self.shown.rows.len(),
        }
    }

    /// There is more to take in, or to let go of, than was done at once: it is to be followed
    /// again.
    #[must_use]
    pub const fn is_behind(&self) -> bool {
        self.behind || !self.leaving.is_empty()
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

    /// How many documents of what is shown arrived and cannot be read, those of a page that has
    /// not ended included: wherever the rows are shown, this is said beside them (SEC-061).
    #[must_use]
    pub const fn unread(&self) -> u64 {
        self.shown.unread.saturating_add(self.shown.unread_coming)
    }

    /// That documents cannot be read, how many, and what that means for the rows (UX-161); none
    /// while each was read.
    #[must_use]
    pub fn unread_notice(&self) -> Option<String> {
        let unread = self.unread();
        (unread > 0).then(|| {
            tr!(
                one: "{count} document of this result is not shown: it holds something that this \
                      version of FireCraft cannot read.",
                other: "{count} documents of this result are not shown: they hold something that \
                        this version of FireCraft cannot read.",
                count = unread
            )
        })
    }

    /// That the documents that cannot be read are in no filter, search or order of the loaded
    /// rows; none while each was read.
    #[must_use]
    pub fn unread_beside(&self) -> Option<String> {
        beside_unread(self.unread())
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
        self.shown.is_listing()
    }

    /// The large read that waits for an answer, and the collection that it would read: this one, or
    /// one below a document of it.
    #[must_use]
    pub fn asks(&self) -> Option<(Spot, LargeRead)> {
        if let Some(asks) = self.asks {
            return Some((self.spot.clone(), asks));
        }
        let (path, asks) = self.below.asks()?;
        Some((self.spot.at(path), asks))
    }

    /// Writes what the JSON view shows: every loaded document that passes, by its ID, as one
    /// value. Only those are written that came since it was written last.
    pub fn write_json(&mut self) {
        let form = self.looks.json.form;
        if self.looks.json.prepared.key == Some((self.revision, form)) {
            return;
        }
        let mut written = self
            .written
            .take()
            .filter(|it| it.reached.base == self.base && it.json.form() == form)
            .unwrap_or_else(|| Written {
                reached: Reached::default(),
                json: ListedJson::new(form, self.this.clone()),
            });
        let from = written.reached.rows;
        let shown = &self.shown;
        let rows = (from..).zip(shown.rows.iter_from(from));
        let rows = rows
            .filter(|(at, _)| !shown.missing.contains(at))
            .filter(|(at, _)| shown.passes.as_ref().is_none_or(|it| it.contains(at)));
        written.json.add(rows.map(|(_, row)| row));
        written.reached = self.reached();
        if written.json.is_large() {
            let widest = written.json.widest();
            self.looks.json.prepare_listed(self.revision, widest);
        } else {
            let text = written.json.text();
            self.looks
                .json
                .prepare_text(self.revision, text, &self.this);
        }
        self.written = Some(written);
    }

    /// The documents that the JSON view shows, by the lines they are on, however large it is.
    #[must_use]
    pub fn documents_in_json(&self) -> Option<&ListedJson> {
        self.written.as_ref().map(|written| &written.json)
    }

    /// The JSON that is shown when it is large, which is written as it is read.
    #[must_use]
    pub fn listed_json(&self) -> Option<&ListedJson> {
        let written = self.written.as_ref()?;
        self.looks.json.is_large().then_some(&written.json)
    }

    /// The whole text of the JSON view.
    #[must_use]
    pub fn json_text(&self) -> String {
        let listed = self.listed_json().map(ListedJson::text);
        listed.unwrap_or_else(|| self.looks.json.text().to_owned())
    }

    /// How many documents are loaded and whether there are more (UX-161).
    #[must_use]
    pub fn count(&self) -> String {
        let count = self.shown.rows.len().saturating_sub(self.marks().deleted);
        let count = u64::try_from(count).unwrap_or(u64::MAX);
        let unread = self.unread();
        if unread > 0 {
            let (shown, all) = (count.to_string(), count.saturating_add(unread).to_string());
            return match self.shown.more {
                More::None => tr!(
                    "{shown} of {all} documents shown, all loaded",
                    shown = shown,
                    all = all
                ),
                More::MayExist => tr!(
                    "{shown} of {all} loaded documents shown, more may exist",
                    shown = shown,
                    all = all
                ),
                More::Exist => tr!(
                    "{shown} of {all} loaded documents shown, more exist",
                    shown = shown,
                    all = all
                ),
            };
        }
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

/// That `unread` documents are not in what is found or filtered (SEC-061); none when there are
/// none.
pub(super) fn beside_unread(unread: u64) -> Option<String> {
    (unread > 0).then(|| {
        tr!(
            one: "Not in it: {count} document that cannot be read here",
            other: "Not in it: {count} documents that cannot be read here",
            count = unread
        )
    })
}
