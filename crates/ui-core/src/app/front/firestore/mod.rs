//! Firestore as the user browses it: the databases of each open connection, what the navigator
//! unfolded, what each tab reads, and what it cost (spec 007, sections 1 to 3 and 11).
//!
//! What is read belongs to the place that asked for it: a tab's documents to that tab while it
//! shows that collection, a listing to its database while a tab of the connection is open. Each
//! holds its own request, and dropping it cancels the request, so a late answer reaches nothing.
//! All of it is the project's data: it lives here only, and no `Debug` form shows it (SEC-091).

pub mod asking;
mod automatic;
pub(super) mod away;
mod changes;
mod check;
pub mod collection;
pub mod columns;
mod counting;
pub mod databases;
pub mod document;
pub mod document_files;
pub mod drafts;
pub mod edit;
pub mod filing;
pub mod halted;
mod leading;
pub mod library;
pub mod listed;
pub mod logged;
pub mod many;
pub mod meter;
pub mod pasting;
pub mod peek;
pub mod query;
pub mod remember;
pub mod rows;
mod running;
mod sending;
pub mod several;
pub mod spot;
pub mod versions;
pub mod views;
pub mod waiting;
pub mod way;
pub mod words;
pub mod writing;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use firecraft_engine::commands::connections::{AddResource, AddResourceParams, ResourceOutput};
use firecraft_engine::commands::saved_queries::DatabaseView;
use firecraft_engine::connections::view::{
    ConnectionView, MethodName, Outcome, ResourceKindName, ServiceName, ServiceReport,
};
use firecraft_engine::{Changes, Invoker, LeadsTo, StoreState, Waiting};
use firecraft_i18n::tr;
use firecraft_model::UtcTime;
use firecraft_model::firestore::query::{Answers, Query, Target};
use firecraft_model::firestore::{DatabaseName, Edition, FieldPath, Map};
use firecraft_ports::LocalTimeFormat;

use self::asking::{Asking, Then, ids_in, place_of};
use self::collection::{Answered, Arranges, Collection, DataView, Item, Kept, Laid, TreeDeed};
use self::columns::{Arrange, Layouts};
use self::counting::Counts;
use self::databases::Databases;
use self::document::Document;
use self::edit::Edit;
use self::library::{Found, InFront, Library, LibraryDeed, Naming, News, Origin};
use self::listed::Listed;
use self::logged::{Logged, Looking};
use self::many::Among;
use self::meter::Meter;
use self::peek::{Peek, Shows};
use self::query::local::Together;
use self::query::totals::Totals;
use self::remember::Remembered;
pub use self::running::LargeRead;
use self::running::{Endings, PageSizes, Reader, Running};
use self::several::choosing::Choosing;
use self::several::picks::Picks;
use self::several::{Several, has_preview, is_more_than_columns};
use self::spot::{Spot, SpotKind};
use self::versions::Version;
use self::views::{Of, SavedViews, ViewDeed, Views};
use self::waiting::Waits;
use self::writing::{Everything, Held, Landed, Now, Touched, WriteDeed, Writing};
use crate::app::connections::Connections;
use crate::app::front::activity::Timing;
use crate::app::view::{ErrorReport, Load, report, said};
use crate::app::workspace::model::{TabId, Visit, Workspace};
use crate::data_views::rows::{DataRow, SortKey};
use crate::data_views::settings::DisplaySettings;
use crate::dates::SystemTime;
use crate::status::Status;
use crate::wire;

/// Who asks before a large read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asker {
    Tab(TabId),
    Listing(Spot),
}

/// The tab in front, and what it shows.
fn in_front(workspace: &Workspace) -> Option<InFront> {
    workspace.focused_tab().map(|tab| {
        let place = &tab.visit().place;
        InFront {
            tab: tab.id(),
            connection: place.connection.clone(),
            spot: Spot::of(place),
        }
    })
}

/// What the user can ask of Firestore. A [`Spot`] prints its kind only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    /// Shows the databases of a connection in the navigator, and lists them the first time.
    Browse(String),
    /// Unfolds or folds Firestore in the navigator.
    ToggleService(String),
    ListDatabases(String),
    Open(Spot),
    OpenInNewTab(Spot),
    /// Opens a database whose ID was typed, and saves the ID once the database answered.
    OpenTyped(Spot),
    /// Unfolds or folds a place in the navigator.
    Toggle(Spot),
    /// Lists what is below a place, again when it was listed: for the tab that asks, or for the
    /// navigator, whose requests are no tab's (PRD-050).
    List(Spot, Option<TabId>),
    More(Spot, Option<TabId>),
    /// Asks once more for a listing that was refused, stopped or not agreed to.
    ListAgain(Spot, Option<TabId>),
    StopListing(Spot),
    /// Reads what a tab that is not loaded shows.
    Load(TabId),
    /// Asks the history once more for the query of a restored tab, which it did not give.
    ReadQueryAgain(TabId),
    /// Lets go of what a tab has read, and keeps its query and its view (UX-311).
    Clear(TabId),
    Refresh(TabId),
    MoreInTab(TabId),
    /// Takes the last page out of the view, without a request (FS-044).
    PreviousInTab(TabId),
    /// Loads what is below the documents in the tree of a tab, or stops that (UX-110, UX-208).
    Tree(TabId, TreeDeed),
    /// Loads what comes next in the panel at this level of a tab: its first page, one more, or the
    /// one that did not come (UX-214). [`TreeDeed::Stop`] stops it.
    Panel(TabId, usize),
    /// Asks once more for a read that was refused, stopped or not agreed to.
    Again(TabId),
    Stop(TabId),
    ShowMissing(TabId, bool),
    /// Runs the query that is written in a tab, when nothing in it is missing or refused.
    Run(TabId),
    /// Adds the conditions of the local filter to the query, and runs it.
    RunFilter(TabId),
    /// Adds the order by a column, downwards when true, to the query, and runs it (UX-103).
    SortOnServer(TabId, Vec<SortKey>),
    /// Arranges the columns of the table of a collection in a tab, or without one of the table of
    /// the tab. Reads no document (UX-101).
    Arrange(TabId, Option<Spot>, Arrange),
    /// What is asked of the saved views. Reads no document (UX-213).
    Views(ViewDeed),
    /// Has the counts, sums and averages of the query calculated.
    Calculate(TabId),
    CalculateAgain(TabId),
    StopCalculating(TabId),
    HideTotals(TabId),
    /// Counts the documents of what a tab shows (FS-010).
    CountShown(TabId),
    /// Counts those of a collection that the navigator names, or stops that.
    Count(Spot),
    StopCounting(Spot),
    /// Asks on which targets the query that is written in a tab runs (FS-211).
    ChooseTargets(TabId),
    /// Runs it on the targets that were chosen, or does not.
    RunOnTargets(bool),
    /// Reads on in one target of such a tab, or tries it again.
    MoreOf(TabId, usize),
    /// Reads the target with this number alone, which was not read when the others were.
    ReadTarget(TabId, usize),
    /// Writes the query of a tab with several targets for the target with this number alone, to
    /// start after its document at this place, in a tab of its own; sends nothing (FS-207).
    StartAfter(TabId, usize, Spot),
    /// Writes, in a new tab of its collection, the query over all its documents that starts after
    /// the one that the navigator names (FS-207). Nothing is read.
    StartAfterNamed(Spot),
    /// Goes on with what the open question for values was asked for, or does not.
    Settle(bool),
    /// Shows the runs of its database in a tab, or the query that is written.
    ShowRuns(TabId, bool),
    /// Saves the query that is written in a tab to a file, or opens one from a file (FS-214).
    SaveFile(TabId),
    OpenFile,
    /// Saves a document to a file, or loads one into its editor (FS-221).
    DocumentFile(document_files::FileDeed),
    /// Brings in the saved queries that were read of a file, or does not (FS-058).
    Import(bool),
    /// What is asked of the runs and the saved queries.
    Library(LibraryDeed),
    /// Deletes what was asked about, or does not.
    Delete(bool),
    /// Saves under the name that is typed, over the one that has it with `replace`.
    Save {
        replace: bool,
    },
    StopSaving,
    /// Runs the query that is written in a tab, which reads another place, in a tab of its own.
    RunThere(TabId),
    /// Reads every collection with the ID of this one, in a tab of its own (FS-046).
    OpenGroup(Spot),
    Back(TabId),
    Forward(TabId),
    /// Reads on after the question before a large read, or does not.
    Answer(Asker, bool),
    ResetMeter(String),
    /// Saves the ID of a database that was typed, after saving failed.
    SaveTyped(Spot),
    /// What is asked of the documents themselves.
    Write(WriteDeed),
    /// Shows a document over the tab in front, to be read only (UX-312). One that the tab has not
    /// loaded is read at once when `told`, because what that costs was said, and otherwise once
    /// the peek has said it. `line` is the target whose row it is, in a result of several.
    Peek {
        spot: Spot,
        line: Option<usize>,
        told: bool,
    },
    /// The same for a saved query, by its ID, which is on this device.
    PeekSaved(String),
    /// Reads the document that is peeked at, or reads it again.
    ReadPeek,
    StopPeek,
    ClosePeek,
    /// Opens what is peeked at in a tab of its own, with what was read of it.
    OpenPeeked,
}

impl Reading {
    /// Whether it opens a run or a saved query, in a tab that is known once it was read.
    #[must_use]
    pub const fn opens_kept(&self) -> bool {
        matches!(
            self,
            Self::Library(LibraryDeed::OpenRun { .. } | LibraryDeed::OpenSaved { .. })
        )
    }
}

/// The question before a large read that waits for an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub asker: Asker,
    /// The collection it would read.
    pub spot: Spot,
    /// How many targets it would read, all of them from their first page.
    pub targets: usize,
    pub read: LargeRead,
}

/// What a tab holds. The tab of a database shows a listing the navigator shares.
#[derive(Debug)]
enum Content {
    Collection(Box<Collection>),
    Document(Box<Document>),
}

impl Content {
    fn spot(&self) -> &Spot {
        match self {
            Self::Collection(collection) => collection.spot(),
            Self::Document(document) => document.spot(),
        }
    }
}

/// How values are shown, and where the system's own time comes from.
type Display = (DisplaySettings, Arc<dyn LocalTimeFormat>);

/// See the module documentation.
#[derive(Default)]
pub struct Firestore {
    /// Where each connection led when it was looked at last: what is here was read there.
    leads: HashMap<String, LeadsTo>,
    databases: HashMap<String, Databases>,
    /// The connections whose Firestore is unfolded in the navigator.
    services: HashSet<String>,
    /// The places unfolded there.
    open: HashSet<Spot>,
    listed: HashMap<Spot, Listed>,
    /// The collections that were counted there.
    counts: Counts,
    /// The automatic count of a query that is still to be taken.
    awaited: automatic::Awaited,
    /// What a tab shows was handed out to be changed since that was last looked at.
    pub(super) handed_out: bool,
    tabs: HashMap<TabId, Content>,
    /// The results of queries on several targets, those of the closed tabs among them.
    results: HashMap<TabId, Several>,
    /// Where such a query is to run.
    pub choosing: Option<Choosing>,
    /// The databases of the saved query that is asked about, when it runs on those alone.
    preset: Option<Vec<DatabaseView>>,
    /// What each tab keeps of the collections in its history, but the one it shows. In memory
    /// only, and for as long as the tab can go back to them.
    kept: HashMap<(TabId, Spot), Kept>,
    /// What the session keeps of the queries, and what came back of them.
    remembered: Remembered,
    /// Databases opened by a typed ID that is not saved yet.
    typed: HashSet<Spot>,
    saving: Vec<(Spot, Running<ResourceOutput>)>,
    /// The typed databases that answered and whose ID could not be saved.
    unsaved: HashMap<Spot, ErrorReport>,
    /// The requests that were cancelled, until they have ended.
    endings: Endings,
    /// The requests that wait before they are sent again.
    waits: Waits,
    pub meter: Meter,
    /// The runs and the saved queries.
    pub library: Library,
    pub filing: filing::Filing,
    /// The files of documents that are being chosen.
    files: document_files::DocumentFiles,
    /// What a query asks for before it runs.
    pub asking: Option<Asking>,
    /// The documents that are edited, and the changes on their way.
    pub writing: Writing,
    /// The documents of a change of the log that were read last, to find out what became of it.
    pub looking: Option<Looking>,
    /// What is shown over the tab in front, to be read only.
    peek: Option<Peek>,
    /// How many peeks were opened.
    peeks: u64,
    /// The saved query that is opened once its place was asked for.
    opening: Option<Origin>,
    /// How many times something was asked for.
    questions: u64,
    /// The remembered layouts of the columns.
    layouts: Layouts,
    /// The saved views.
    pub views: Views,
    /// How values are shown now, for the local filter of a saved view.
    display: Option<Display>,
    /// The page sizes of the tabs that have one of their own.
    sizes: PageSizes,
}

impl std::fmt::Debug for Firestore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("firestore"))
            .field(wire!("listed"), &self.listed.len())
            .field(wire!("tabs"), &self.tabs)
            .finish_non_exhaustive()
    }
}

/// The edition of the database at `spot`, as far as `databases` tell it.
fn edition_of(databases: &HashMap<String, Databases>, spot: &Spot) -> Edition {
    let edition = databases
        .get(&spot.connection)
        .and_then(|databases| databases.get(&spot.database))
        .and_then(|database| database.edition.value.as_ref());
    match edition {
        Some(value) if value.shown.eq_ignore_ascii_case(wire!("enterprise")) => Edition::Enterprise,
        _ => Edition::Standard,
    }
}

/// The name the meter knows `tab` by.
#[must_use]
pub fn tab_name(tab: TabId) -> String {
    tab.raw().to_string()
}

/// Whether the connection reads emulators, whose requests are not billed.
#[must_use]
pub fn is_emulator(view: &ConnectionView) -> bool {
    view.method == MethodName::Emulator
}

/// Whether `view` can offer Firestore at all: a connection to emulators needs the address of a
/// Firestore emulator (UX-366).
#[must_use]
pub fn is_offered(view: &ConnectionView) -> bool {
    !is_emulator(view)
        || view
            .emulators
            .iter()
            .any(|emulator| emulator.service == ServiceName::Firestore)
}

/// What the last connection test says when it did not reach Firestore, and when that was.
#[must_use]
pub fn unreachable(view: &ConnectionView) -> Option<(&ServiceReport, UtcTime)> {
    let last = view.last_test.as_ref()?;
    let report = last
        .test
        .services
        .iter()
        .find(|service| service.service == ServiceName::Firestore)?;
    (report.outcome != Outcome::Reachable).then_some((report, last.at))
}

/// The row of `collection` that is the document at `spot`, with its place among the rows.
fn row_at<'a>(collection: &'a Collection, spot: &Spot) -> Option<(usize, &'a DataRow)> {
    // Most rows are told apart by their ID, without the path of each being made.
    let path = spot.path().unwrap_or_default();
    let rows = collection.rows().iter().enumerate();
    let mut rows = rows.filter(|(_, row)| path.ends_with(row.id.as_str()));
    let row = rows.find(|(at, _)| collection.spot_of(*at).as_ref() == Some(spot));
    row.map(|(at, row)| (at, &**row))
}

/// What `collection` holds of the document at `spot`, and its place among the rows; none for one
/// that the tree has loaded below a document. In a collection group it can be both, and is then the
/// later version.
fn newest_in<'a>(collection: &'a Collection, spot: &Spot) -> Option<(Option<usize>, &'a DataRow)> {
    let top = row_at(collection, spot).map(|(at, row)| (Some(at), row));
    let below = collection.found_below(spot).map(|row| (None, row));
    match (top, below) {
        (Some(top), Some(below)) if rows::stand(top.1) > rows::stand(below.1) => Some(top),
        (top, below) => below.or(top),
    }
}

/// The engine for the requests of `asks`; none is the navigator.
fn in_tab(engine: &Reader, asks: Option<TabId>) -> Reader {
    asks.map_or_else(|| engine.clone(), |tab| engine.in_tab(tab))
}

impl Firestore {
    #[must_use]
    pub fn databases(&self, connection: &str) -> Option<&Databases> {
        self.databases.get(connection)
    }

    #[must_use]
    pub fn is_service_open(&self, connection: &str) -> bool {
        self.services.contains(connection)
    }

    #[must_use]
    pub fn is_open(&self, spot: &Spot) -> bool {
        self.open.contains(spot)
    }

    /// What is listed below `spot`; none until something asked for it.
    #[must_use]
    pub fn listed(&self, spot: &Spot) -> Option<&Listed> {
        self.listed.get(spot)
    }

    /// The count of the documents of a collection that the navigator names (FS-010).
    #[must_use]
    pub fn count_of(&self, spot: &Spot) -> Option<&Totals> {
        self.counts.get(spot)
    }

    /// The counts that ended since this was last asked, to be said.
    pub fn take_counted(&mut self) -> Vec<(Spot, Totals)> {
        self.counts.take_ended()
    }

    #[must_use]
    pub fn collection(&self, tab: TabId) -> Option<&Collection> {
        match self.tabs.get(&tab)? {
            Content::Collection(collection) => Some(collection),
            Content::Document(_) => None,
        }
    }

    pub fn collection_mut(&mut self, tab: TabId) -> Option<&mut Collection> {
        self.handed_out = true;
        match self.tabs.get_mut(&tab)? {
            Content::Collection(collection) => Some(collection),
            Content::Document(_) => None,
        }
    }

    #[must_use]
    pub fn document(&self, tab: TabId) -> Option<&Document> {
        match self.tabs.get(&tab)? {
            Content::Document(document) => Some(document),
            Content::Collection(_) => None,
        }
    }

    pub fn document_mut(&mut self, tab: TabId) -> Option<&mut Document> {
        match self.tabs.get_mut(&tab)? {
            Content::Document(document) => Some(document),
            Content::Collection(_) => None,
        }
    }

    /// The type of `tab`, which stands at `spot`, in words (FS-300): what its documents are of, or
    /// are once they are read again after a restart.
    #[must_use]
    pub fn kind_of(&self, tab: TabId, spot: &Spot) -> String {
        let query = match self.tabs.get(&tab).filter(|content| content.spot() == spot) {
            Some(Content::Collection(collection)) => collection.query(),
            Some(Content::Document(_)) => None,
            None => (self.kept.get(&(tab, spot.clone()))).and_then(collection::Kept::query),
        };
        match query {
            Some(query) if query.target.all_descendants => tr!("Collection-group query"),
            Some(query) if query::in_short(query).is_some() => tr!("Query result"),
            _ => spot.kind().name(),
        }
    }

    /// The edition of the database of `spot`, for its limits: Standard until it is known.
    #[must_use]
    pub fn edition(&self, spot: &Spot) -> Edition {
        edition_of(&self.databases, spot)
    }

    /// The edition of the database that `tab` shows.
    #[must_use]
    pub fn edition_in(&self, tab: TabId) -> Edition {
        // Of a result, that of the database whose documents its filter names.
        if let Some(filter) = self.several(tab).and_then(Several::filter) {
            return self.edition(filter.conditions().spot());
        }
        self.tabs
            .get(&tab)
            .map_or(Edition::Standard, |content| self.edition(content.spot()))
    }

    /// The longest wait before a request of `tab` is sent again (ARC-052); without a tab, before one
    /// of the navigator's.
    #[must_use]
    pub fn waiting(&self, tab: Option<TabId>) -> Option<Waiting> {
        self.waits.of(|held| held.tab == tab)
    }

    /// The same for the requests that list what is below `spot`.
    #[must_use]
    pub fn listing_waits(&self, spot: &Spot) -> Option<Waiting> {
        self.waits.of(|held| held.below.as_ref() == Some(spot))
    }

    /// The question before a large read that waits for an answer: of the tab `focused` first.
    #[must_use]
    pub fn question(&self, focused: Option<TabId>) -> Option<Question> {
        let of_tab = focused.and_then(|tab| {
            if let Some(several) = self.several(tab) {
                let (read, at) = several.asks()?;
                let (targets, first) = several.asked_now();
                let line = several.lines().get(at.or(first).unwrap_or(0))?;
                return Some(Question {
                    asker: Asker::Tab(tab),
                    spot: line.goal.spot(),
                    targets: at.map_or(targets, |_| 1),
                    read,
                });
            }
            let (spot, read) = self.collection(tab)?.asks()?;
            Some(Question {
                targets: 1,
                asker: Asker::Tab(tab),
                spot,
                read,
            })
        });
        of_tab.or_else(|| {
            self.listed.iter().find_map(|(spot, listed)| {
                Some(Question {
                    targets: 1,
                    asker: Asker::Listing(spot.clone()),
                    spot: spot.clone(),
                    read: listed.asks()?,
                })
            })
        })
    }

    /// Why the ID of the database at `spot`, which was typed and answered, is not saved.
    #[must_use]
    pub fn unsaved(&self, spot: &Spot) -> Option<&ErrorReport> {
        self.unsaved.get(spot)
    }

    /// The databases of `connection` that were typed and could not be saved, in order.
    #[must_use]
    pub fn unsaved_in(&self, connection: &str) -> Vec<&Spot> {
        let mut spots: Vec<&Spot> = self
            .unsaved
            .keys()
            .filter(|spot| spot.connection == connection)
            .collect();
        spots.sort_by(|a, b| a.database.cmp(&b.database));
        spots
    }

    /// Drops what belongs to a tab or a connection that is not open any more, and cancels what
    /// is still being read for it.
    pub(super) fn let_go(&mut self, workspace: &Workspace) {
        let connected: HashSet<&str> = workspace
            .tabs()
            .into_iter()
            .map(|tab| tab.visit().place.connection.as_str())
            .collect();
        let kept = |spot: &Spot| connected.contains(spot.connection.as_str());
        self.databases
            .retain(|id, _| connected.contains(id.as_str()));
        self.services.retain(|id| connected.contains(id.as_str()));
        self.open.retain(kept);
        self.listed.retain(|spot, _| kept(spot));
        self.counts.retain(kept);
        self.typed.retain(kept);
        self.unsaved.retain(|spot, _| kept(spot));
        let left: Vec<TabId> = self
            .tabs
            .iter()
            .filter(|(tab, content)| {
                !workspace.tab(**tab).is_some_and(|tab| {
                    tab.loaded() && Spot::of(&tab.visit().place).as_ref() == Some(content.spot())
                })
            })
            .map(|(tab, _)| *tab)
            .collect();
        for tab in left {
            self.put_away(tab);
        }
        let there = |tab: TabId| {
            workspace.tab(tab).is_some() || workspace.closed().iter().any(|it| it.tab == tab)
        };
        if !self.sizes.keys().all(|tab| there(*tab)) {
            Rc::make_mut(&mut self.sizes).retain(|tab, _| there(*tab));
        }
        let stays = |peek: &Peek| peek.is_over(workspace);
        if !self.peek.as_ref().is_none_or(stays) {
            self.peek = None;
        }
        self.let_go_of_results(workspace);
        self.writing.let_go(workspace);
        self.remembered.let_go(workspace);
        self.kept
            .retain(|(tab, spot), _| remember::is_kept_for(workspace, *tab, spot));
    }

    /// What `tab` holds of the document at `spot`; none when it does not show it.
    fn held(&self, tab: TabId, spot: &Spot) -> Option<Held> {
        let edition = self.edition(spot);
        let (version, partial, this, home) = match self.tabs.get(&tab)? {
            // Nothing is known of one that was not read where its connection leads now.
            Content::Document(document)
                if document.spot() == spot && document.found().is_some() =>
            {
                (
                    document.row().and_then(Version::of_row),
                    false,
                    document.this().clone(),
                    document.spot().clone(),
                )
            }
            Content::Document(_) => return None,
            Content::Collection(collection) => {
                let held = newest_in(collection, spot);
                // Its panels lead to collections below its documents, in the same database.
                let is_collection = spot.kind() == SpotKind::Collection
                    && spot
                        .path()
                        .is_some_and(|path| collection.spot().at(path) == *spot);
                if held.is_none() && !is_collection {
                    return None;
                }
                // What is loaded below a document is whole.
                let is_below = held.is_some_and(|(at, _)| at.is_none());
                (
                    held.and_then(|(_, row)| Version::of_row(row)),
                    collection.is_partial() && !is_below,
                    collection.this().clone(),
                    collection.spot().clone(),
                )
            }
        };
        Some(Held {
            version,
            partial,
            this,
            edition,
            home,
        })
    }

    /// Whether what `tab` holds of the document at `spot` is only some of its fields (FS-045).
    #[must_use]
    pub fn is_in_part(&self, tab: TabId, spot: &Spot) -> bool {
        self.held(tab, spot).is_some_and(|held| held.partial)
    }

    /// Whether what `tab` holds of the field at `path` of that document may be only a part of it,
    /// since a field below it was asked for (FS-045).
    #[must_use]
    pub fn is_field_in_part(&self, tab: TabId, spot: &Spot, path: &FieldPath) -> bool {
        self.asks_below(tab, path) && self.is_in_part(tab, spot)
    }

    /// Whether the query that `tab` shows the result of asked for a field below the one at `path`,
    /// so that of this one only a part may have come (FS-045).
    #[must_use]
    pub fn asks_below(&self, tab: TabId, path: &FieldPath) -> bool {
        let query = match self.several(tab) {
            Some(several) => several.query(),
            None => self.collection(tab).and_then(Collection::query),
        };
        let asked = query.and_then(Query::projected_fields).unwrap_or_default();
        let goes_into = |asked: &FieldPath| {
            asked.segments().len() > path.segments().len()
                && asked.segments().starts_with(path.segments())
        };
        asked.iter().any(goes_into)
    }

    /// What is shown over the tab in front, to be read only (UX-312).
    #[must_use]
    pub const fn peek(&self) -> Option<&Peek> {
        self.peek.as_ref()
    }

    /// Lets go of it, and of the read that is on its way for it.
    pub fn close_peek(&mut self) {
        self.peek = None;
    }

    /// What `tab` has loaded of the document at `spot`; none when a peek has to read it. A row
    /// that a query brought some fields of is not the document. In a result of several targets it is
    /// as the target `line` has it, which is that of the row that is meant, or else as the last one
    /// that brought it.
    #[must_use]
    pub fn known_in(
        &self,
        tab: TabId,
        line: Option<usize>,
        spot: &Spot,
    ) -> Option<document::Found> {
        if let Some(several) = self.several(tab) {
            let row = match line {
                Some(line) => several.found_in(line, spot),
                None => several.found(spot),
            };
            let row = row.filter(|_| !several.is_partial())?;
            return Some(document::Found::Document(row.clone()));
        }
        match self.tabs.get(&tab)? {
            Content::Document(document) => {
                let found = document.found().filter(|_| document.spot() == spot);
                found.cloned()
            }
            Content::Collection(collection) => {
                let (at, row) = newest_in(collection, spot)?;
                let Some(at) = at else {
                    return Some(if row.is_deleted() {
                        let at = row.gone;
                        document::Found::Missing { gone: true, at }
                    } else {
                        document::Found::Document(row.clone())
                    });
                };
                if collection.is_partial() {
                    return None;
                }
                Some(if collection.missing().contains(&at) {
                    let gone = row.is_deleted();
                    document::Found::Missing { gone, at: row.gone }
                } else {
                    document::Found::Document(row.clone())
                })
            }
        }
    }

    /// Shows a document as a change left it, wherever it is shown.
    fn land(&mut self, landed: Landed) {
        let Landed {
            spot,
            to,
            this,
            path,
            now,
        } = landed;
        // It is of no document that is there now.
        if self.leads.get(&spot.connection) != Some(&to) {
            return;
        }
        let (now, gone) = match now {
            Now::Is(version) => (Some(Arc::new(version)), None),
            // When it was missed is not known: the document that a view holds stays there. One that
            // is hidden though it exists is worse than one that is shown and gone, which every
            // change of it finds out.
            Now::Gone(None) => return,
            Now::Gone(gone) => (None, gone),
            Now::Read => {
                let shown = self.tabs.values().any(|content| match content {
                    Content::Collection(collection) => {
                        collection.knows(&spot, &path) || collection.awaits(&spot)
                    }
                    Content::Document(document) => *document.spot() == spot,
                });
                let shown = shown
                    || self
                        .results
                        .values()
                        .any(|it| it.knows(&spot, &path) || it.awaits(&spot, &path));
                let peeked = self.peek.as_ref().and_then(Peek::shown_document);
                if shown || peeked.is_some_and(|it| *it.spot() == spot) {
                    self.writing.read_again(Touched {
                        spot,
                        to,
                        this,
                        path,
                    });
                }
                return;
            }
            Now::Unread => {
                for content in self.tabs.values_mut() {
                    if let Content::Collection(collection) = content {
                        collection.lost(&spot, &path);
                    }
                }
                for result in self.results.values_mut() {
                    result.lost(&spot, &path);
                }
                return;
            }
        };
        for content in self.tabs.values_mut() {
            match content {
                Content::Collection(collection) => {
                    collection.landed(&spot, &path, now.as_ref(), gone);
                }
                Content::Document(document) if *document.spot() == spot => {
                    document.landed(&path, now.as_deref(), gone);
                }
                Content::Document(_) => {}
            }
        }
        for result in self.results.values_mut() {
            result.landed(&spot, &path, now.as_ref(), gone);
        }
        let peeked = self.peek.as_mut().and_then(Peek::document_mut);
        // One that waits for the user to have it read goes on waiting.
        if let Some(peeked) = peeked
            && *peeked.spot() == spot
            && (peeked.found().is_some() || peeked.is_loading())
        {
            peeked.landed(&path, now.as_deref(), gone);
        }
        for listed in self.listed.values_mut() {
            listed.landed(&spot, now.as_deref(), gone);
        }
    }

    /// Drops what `tab` holds, but for what it keeps of a collection.
    fn put_away(&mut self, tab: TabId) {
        match self.tabs.remove(&tab) {
            Some(Content::Collection(collection)) => {
                let spot = collection.spot().clone();
                if let Some(kept) = collection.leave() {
                    self.kept.insert((tab, spot), kept);
                }
            }
            Some(Content::Document(document)) => self.remembered.leaves_document(tab, &document),
            None => {}
        }
    }

    /// What the query asks, in a few words, that loading `spot` in `tab` runs again.
    #[must_use]
    pub fn runs_again(&self, tab: TabId, spot: &Spot) -> Option<String> {
        self.kept.get(&(tab, spot.clone()))?.in_short()
    }

    // ----- following ----------------------------------------------------------------------------

    /// Takes in what was read, and lets go of what no tab stands for any more.
    pub(super) fn follow(
        &mut self,
        engine: &Invoker,
        workspace: &Workspace,
        connections: &Connections,
        timing: Timing<'_>,
    ) {
        let now = timing.clock.now_utc();
        self.let_go(workspace);
        self.follow_leads(workspace, connections);
        self.follow_restored(engine, connections, timing);
        let reader = Reader::new(engine, &self.endings, &self.sizes, &self.waits);
        // What was cancelled may have read something until then (FS-140).
        let mut ended = self.endings.ended();
        for databases in self.databases.values_mut() {
            ended |= databases.follow(now).is_some();
        }
        ended |= self.counts.follow();
        let mut answered = Vec::new();
        for (spot, listed) in &mut self.listed {
            if let Some(read) = listed.follow(&in_tab(&reader, listed.asked_by)) {
                ended = true;
                if read && self.typed.contains(spot) {
                    answered.push(spot.clone());
                }
            }
        }
        for spot in answered {
            self.typed.remove(&spot);
            self.save(&reader, spot);
        }
        let (databases, unsaved) = (&mut self.databases, &mut self.unsaved);
        self.saving.retain_mut(|(spot, running)| {
            let Some(result) = running.ended() else {
                return true;
            };
            match result {
                Ok(_) => {
                    if let Some(databases) = databases.get_mut(&spot.connection) {
                        databases.added(&spot.database);
                    }
                }
                Err(error) => {
                    let what = tr!("The database ID was not saved with the connection.");
                    unsaved.insert(spot.clone(), report(&error, &what));
                }
            }
            false
        });
        ended |= self.take_in(&reader);
        ended |= self.follow_results(&reader, connections);
        self.count_by_itself(&reader, workspace, connections, timing);
        self.lay_out(&reader);
        self.judge_everything();
        ended |= self.writing.follow(&reader, connections);
        let mut found = self.writing.take_landed();
        if let Some(looking) = &mut self.looking {
            let (over, output) = looking.follow(&mut found);
            ended |= over;
            // The change may be one of this session.
            if let Some(output) = output {
                self.writing.found_in_log(&looking.logged, &output);
            }
        }
        for landed in found {
            self.land(landed);
        }
        self.results.values_mut().for_each(Several::settle_landed);
        if ended {
            self.meter.note();
        }
        self.meter.follow(&reader);
        self.waits.follow(timing);
    }

    /// Whether a tab has more to take in, or to let go of, than was done at once.
    pub(super) fn is_behind(&self) -> bool {
        let results = self.results.values().any(Several::is_behind);
        results
            || self.tabs.values().any(|content| match content {
                Content::Collection(collection) => collection.is_behind(),
                Content::Document(_) => false,
            })
    }

    /// Takes in what the tabs asked for and what has arrived by now. Whether a request ended.
    fn take_in(&mut self, reader: &Reader) -> bool {
        let mut ended = self.peek.as_mut().is_some_and(Peek::follow);
        let mut without = Vec::new();
        let mut told = Vec::new();
        for (tab, content) in &mut self.tabs {
            let engine = reader.in_tab(*tab);
            ended |= match content {
                Content::Collection(collection) => {
                    let (below, said) = collection.follow_below(&engine);
                    told.extend(said);
                    let over = collection.follow(&engine).is_some() || below;
                    if over {
                        let spot = collection.spot();
                        self.library.ran(&spot.connection, &spot.database);
                    }
                    over
                }
                Content::Document(document) => {
                    let over = document.follow();
                    if over == Some(true) && document.is_missing() {
                        let again = document.was_refreshed();
                        without.push((*tab, document.spot().clone(), again));
                    }
                    over.is_some()
                }
            };
        }
        // Where there is no document, what lies below the path is all there is to see (FS-007).
        for (tab, spot, again) in without {
            if again {
                self.list(reader, &spot, Some(tab));
            } else {
                self.list_once(reader, &spot, Some(tab));
            }
        }
        for said in told {
            self.writing.say(Status::Info, said);
        }
        ended
    }

    /// The columns of the table that `tab` shows, as the user arranged them: that of a collection,
    /// or of a query on several targets.
    #[must_use]
    pub fn laid(&self, tab: TabId) -> Option<Laid<'_>> {
        let several = || self.results.get(&tab).map(Several::laid);
        self.collection(tab).map(Collection::laid).or_else(several)
    }

    /// The columns of the table that is in use in `tab`: in the panels that of the one in use, and
    /// none when that holds no documents.
    #[must_use]
    pub fn laid_in_use(&self, tab: TabId) -> Option<Laid<'_>> {
        match self.collection(tab) {
            Some(collection) => Some(collection.table_in_use()?.laid()),
            None => self.laid(tab),
        }
    }

    /// The columns of the table of the collection at `spot` in `tab`; without one of the table of
    /// the tab.
    #[must_use]
    pub fn laid_at(&self, tab: TabId, spot: Option<&Spot>) -> Option<Laid<'_>> {
        match spot {
            Some(spot) => Some(self.collection(tab)?.table_of(spot)?.laid()),
            None => self.laid(tab),
        }
    }

    fn arranges_at(&mut self, tab: TabId, spot: Option<&Spot>) -> Option<&mut dyn Arranges> {
        let own = self.collection(tab).map(Collection::spot);
        let Some(spot) = spot.filter(|spot| Some(*spot) != own) else {
            return self.arranges(tab);
        };
        let sheet = self.collection_mut(tab)?.sheet_mut(spot.path()?)?;
        Some(sheet)
    }

    fn arranges(&mut self, tab: TabId) -> Option<&mut dyn Arranges> {
        if let Some(several) = self.results.get_mut(&tab) {
            return Some(several);
        }
        match self.tabs.get_mut(&tab)? {
            Content::Collection(collection) => Some(&mut **collection),
            Content::Document(_) => None,
        }
    }

    /// Gives every table the layout of its pattern, and has remembered what the user changed.
    fn lay_out(&mut self, engine: &Reader) {
        let mut used = HashSet::new();
        for content in self.tabs.values_mut() {
            if let Content::Collection(collection) = content {
                collection.open_sheets();
                collection.each_table(|table| used.extend(table.pattern()));
            }
        }
        let results = self.results.values().filter(|it| it.is_loaded());
        used.extend(results.filter_map(Arranges::pattern));
        for failed in self.layouts.follow(engine, used) {
            self.writing.warn(failed);
        }
        self.lay_as_known();
    }

    /// Gives every table the layout of its pattern, as far as that is known.
    fn lay_as_known(&mut self) {
        let layouts = &self.layouts;
        let mut lay = |table: &mut dyn Arranges| {
            if let Some(pattern) = table.pattern()
                && let Some((version, layout)) = layouts.get(&pattern)
                && table.lacks_layout(&pattern, version)
            {
                table.take_layout(pattern, version, layout.cloned());
            }
        };
        for content in self.tabs.values_mut() {
            if let Content::Collection(collection) = content {
                collection.each_table(&mut lay);
            }
        }
        for result in self.results.values_mut().filter(|it| it.is_loaded()) {
            lay(result);
        }
    }

    /// Chooses `item` in a panel of `tab` ([`Collection::choose_in_panel`]). The panel after it is
    /// laid out as its collection is remembered.
    pub fn choose_in_panel(&mut self, tab: TabId, level: usize, item: Option<Item>) -> bool {
        let Some(collection) = self.collection_mut(tab) else {
            return false;
        };
        let asks = collection.choose_in_panel(level, item);
        self.lay_as_known();
        asks
    }

    // ----- the saved views ----------------------------------------------------------------------

    /// What the saved views of `tab` are listed for. A result is of the pattern that its targets
    /// share, and has none without.
    fn views_of(&self, tab: TabId) -> Option<Of> {
        if let Some(several) = self.results.get(&tab) {
            let spot = several.lines().first()?.goal.spot();
            return several
                .is_loaded()
                .then(|| several.pattern())?
                .map(|pattern| Of::new(pattern, &spot));
        }
        let collection = self.collection(tab)?;
        Some(Of::new(collection.pattern()?, collection.spot()))
    }

    /// The saved views for what `tab` shows; none until they are known.
    #[must_use]
    pub fn views_in(&self, tab: TabId) -> Option<&Load<SavedViews>> {
        self.views.get(&self.views_of(tab)?)
    }

    fn views_used(&self) -> HashSet<Of> {
        let tabs = self.tabs.keys().chain(self.results.keys());
        tabs.filter_map(|tab| self.views_of(*tab)).collect()
    }

    /// Begins to read the saved views of what is shown by now.
    pub(super) fn read_views(&mut self, engine: &Invoker, state: &StoreState) {
        let used = self.views_used();
        self.views.read(engine, state, used);
    }

    /// Takes in what the engine did with the saved views, and shows what was opened since as the
    /// default view of its pattern says (UX-101).
    pub(super) fn follow_views(
        &mut self,
        engine: &Invoker,
        store: (&StoreState, &Changes),
        display: Display,
    ) {
        self.display = Some(display);
        let used = self.views_used();
        for news in self.views.follow(engine, store, used) {
            match news {
                views::News::Saved(tab, of, name) => {
                    let still = self.views_of(tab) == Some(of);
                    if let Some(table) = self.arranges(tab).filter(|_| still) {
                        table.be_view(&name);
                    }
                }
                views::News::Renamed { pattern, from, to } => {
                    let tabs = self.tabs.keys().chain(self.results.keys());
                    for tab in tabs.copied().collect::<Vec<_>>() {
                        if let Some(table) = self.arranges(tab)
                            && table.laid().saved_view() == Some(&from)
                            && table.pattern().as_ref() == Some(&pattern)
                        {
                            table.be_view(&to);
                        }
                    }
                    let kept = self.kept.values_mut();
                    kept.for_each(|kept| kept.was_renamed(&pattern, &from, &to));
                }
            }
        }
        let tabs = self.tabs.keys().chain(self.results.keys());
        let tabs: Vec<_> = tabs.copied().collect();
        let mut settled = false;
        let mut failed = None;
        for tab in tabs {
            if !self.arranges(tab).is_some_and(|it| it.is_fresh()) {
                continue;
            }
            let default = match self.views_in(tab) {
                None | Some(Load::Loading) => continue,
                Some(Load::Failed(why)) => {
                    failed = Some(why.message.clone());
                    None
                }
                Some(Load::Ready(saved)) => saved.views.iter().find(|view| view.default),
            };
            let default = default.map(|view| view.name.clone());
            settled = true;
            if let Some(name) = default {
                self.show_saved(tab, &name);
            } else if let Some(table) = self.arranges(tab) {
                table.be_settled();
            }
        }
        self.views.said.extend(failed.map(Err));
        if settled {
            let reader = Reader::new(engine, &self.endings, &self.sizes, &self.waits);
            self.lay_out(&reader);
        }
    }

    /// How values are shown now.
    fn shown_as(&self) -> Option<(DisplaySettings, SystemTime)> {
        let (settings, system) = self.display.as_ref()?;
        Some((settings.clone(), SystemTime::new(Arc::clone(system))))
    }

    /// Shows `tab` as the view that is saved under `name`.
    fn show_saved(&mut self, tab: TabId, name: &str) {
        let edition = self.edition_in(tab);
        let view = self.views_of(tab);
        let view = view.and_then(|of| self.views.named(&of, name).cloned());
        let (Some(view), Some(display)) = (view, self.shown_as()) else {
            return;
        };
        if let Some(several) = self.results.get_mut(&tab) {
            if !several.show_view(&view) {
                self.views.said.push(Ok(tr!(
                    "The view is shown without its order, local filter and panels: a result of \
                     several targets takes its columns only."
                )));
            }
            return;
        }
        let withheld = view.filter_values_withheld;
        let Some(collection) = self.collection_mut(tab) else {
            return;
        };
        let said = match collection.show_view(&view, display, edition) {
            Together::Whole if collection.looks.view == DataView::Panels && withheld => tr!(
                "The view is shown from its first panel: what was chosen in its panels was saved \
                 with another connection or database."
            ),
            Together::Whole => return,
            Together::Withheld if collection.looks.view == DataView::Panels => tr!(
                "The view is shown from its first panel and without the values of its local \
                 filter: they were saved with another connection or database. Enter values, or \
                 clear the filter."
            ),
            Together::Withheld => tr!(
                "The view is shown without the values of its local filter: they were saved with \
                 another connection or database. Enter values, or clear the filter."
            ),
            Together::OtherDocuments => tr!(
                "The view is shown without the values of its local filter: it compares with \
                 documents of another collection than this one. Enter values, or clear the filter."
            ),
        };
        self.views.said.push(Ok(said));
    }

    fn do_to_views(&mut self, invoker: &Invoker, engine: &Reader, deed: ViewDeed) {
        match deed {
            ViewDeed::Apply(tab, name) => self.show_saved(tab, &name),
            ViewDeed::Leave(tab) => {
                if let Some(several) = self.results.get_mut(&tab) {
                    several.leave_view();
                    self.lay_out(engine);
                    return;
                }
                let edition = self.edition_in(tab);
                if let Some(display) = self.shown_as()
                    && let Some(collection) = self.collection_mut(tab)
                {
                    collection.leave_view(display, edition);
                    self.lay_out(engine);
                }
            }
            ViewDeed::Save {
                tab,
                ref name,
                replace,
            } => {
                let edition = self.edition_in(tab);
                let of = self.views_of(tab);
                let state = if let Some(several) = self.results.get(&tab) {
                    let before = of.as_ref().and_then(|of| self.views.named(of, name));
                    let is_more = |view: &_| is_more_than_columns(view) || has_preview(view);
                    if replace && before.is_some_and(is_more) {
                        // What a result does not have would be lost without a word.
                        Some(Err(tr!(
                            "This view also keeps an order, a local filter, panels or a preview \
                             of the documents, which a result of several targets has not. Enter \
                             another name, or replace the view from the tab of a collection."
                        )))
                    } else {
                        Some(Ok((several.as_view(), None)))
                    }
                } else {
                    self.collection(tab).map(|it| it.as_view(edition))
                };
                match (state, of) {
                    (Some(Ok(state)), Some(of)) => {
                        let place = self.leads.get(&of.connection).cloned();
                        self.views.save(invoker, of, deed, state, place);
                    }
                    (Some(Err(why)), _) => self.views.refuse(deed, why),
                    _ => {}
                }
            }
            ViewDeed::Rename { tab, .. } | ViewDeed::Default { tab, .. } => {
                if let Some(of) = self.views_of(tab) {
                    self.views.change(invoker, of, deed);
                }
            }
            ViewDeed::AskDelete(tab, name) => {
                if let Some(of) = self.views_of(tab) {
                    self.views.ask_delete(invoker, tab, of, name);
                }
            }
            ViewDeed::Delete(true) => self.views.confirm_delete(invoker),
            ViewDeed::Delete(false) => self.views.removing = None,
            ViewDeed::ReadAgain => self.views.read_again(),
        }
    }

    // ----- asking -------------------------------------------------------------------------------

    /// Undoes a change of the log as it was shown (JOB-121).
    pub(super) fn undo_logged(
        &mut self,
        invoker: &Invoker,
        connections: &Connections,
        logged: &Logged,
    ) {
        let engine = Reader::new(invoker, &self.endings, &self.sizes, &self.waits);
        self.writing.undo_logged(&engine, connections, logged);
    }

    /// Asks the log what became of one of its changes.
    pub(super) fn look_up_logged(&mut self, invoker: &Invoker, logged: Logged) {
        let engine = Reader::new(invoker, &self.endings, &self.sizes, &self.waits);
        self.looking = Looking::begin(&engine, logged);
    }

    fn list_databases(&mut self, engine: &Reader, connection: &str) {
        self.databases
            .entry(connection.to_owned())
            .or_default()
            .list(engine, connection);
    }

    /// The user took a database off the list of `connection`.
    pub(super) fn forget_added(&mut self, connection: &str, id: &str) {
        self.typed
            .retain(|spot| spot.connection != connection || spot.database != id);
        if let Some(databases) = self.databases.get_mut(connection) {
            databases.taken_off(id);
        }
    }

    /// Unfolds Firestore of `view`, and lists its databases the first time (FS-001), unless the
    /// last test did not reach it: then the user asks for that (UX-366).
    fn browse(&mut self, engine: &Reader, view: &ConnectionView) {
        self.services.insert(view.id.clone());
        let asked = self
            .databases
            .get(&view.id)
            .is_some_and(Databases::is_asked);
        if !asked && unreachable(view).is_none() && is_offered(view) {
            self.list_databases(engine, &view.id);
        }
    }

    /// Saves the ID of a database that was typed and has answered (FS-004).
    fn save(&mut self, engine: &Reader, spot: Spot) {
        self.unsaved.remove(&spot);
        let params = AddResourceParams {
            connection: spot.connection.clone(),
            kind: ResourceKindName::FirestoreDatabase,
            name: spot.database.clone(),
        };
        // It answered where the connection led then, and is listed for no other place.
        let running = match self.leads.get(&spot.connection) {
            Some(place) => engine.call_there::<AddResource>(params, None, place),
            None => engine.call::<AddResource>(params),
        };
        self.saving.push((spot, running));
    }

    /// The listing below `spot`, and the engine that `asks` for it.
    fn asking(
        &mut self,
        engine: &Reader,
        spot: &Spot,
        asks: Option<TabId>,
    ) -> (&mut Listed, Reader) {
        let listed = self
            .listed
            .entry(spot.clone())
            .or_insert_with(|| Listed::new(spot.clone()));
        listed.asked_by = asks;
        (listed, in_tab(engine, asks))
    }

    fn list(&mut self, engine: &Reader, spot: &Spot, asks: Option<TabId>) {
        let (listed, engine) = self.asking(engine, spot, asks);
        listed.refresh(&engine);
    }

    fn list_once(&mut self, engine: &Reader, spot: &Spot, asks: Option<TabId>) {
        if !self.listed.contains_key(spot) {
            self.list(engine, spot, asks);
        }
    }

    /// Reads what `tab` shows: this is what a user asks for by opening it, or, with `again`, by
    /// loading what it went back to, with its query (UX-023).
    fn load(
        &mut self,
        engine: &Reader,
        workspace: &mut Workspace,
        tab: TabId,
        project: &str,
        again: bool,
    ) {
        let Some(spot) = workspace
            .tab(tab)
            .and_then(|tab| Spot::of(&tab.visit().place))
        else {
            return;
        };
        let Some(this) = DatabaseName::new(project, &spot.database) else {
            return;
        };
        self.put_away(tab);
        self.remembered.was_loaded(tab);
        let section = self.remembered.take_section(tab, &spot).filter(|_| again);
        if !again {
            // It is opened, not gone back to.
            self.remembered.forget_scrolled(tab, &spot);
        }
        workspace.set_loaded(tab, true);
        let in_tab = engine.in_tab(tab);
        let content = match spot.kind() {
            SpotKind::Database => {
                self.list_once(engine, &spot, Some(tab));
                return;
            }
            SpotKind::Collection => {
                let kept = self.kept.remove(&(tab, spot.clone()));
                let looked = self.remembered.give_up(tab, &spot);
                let kept = kept
                    .or_else(|| looked.map(|looked| Kept::restored(&spot, &this, None, looked)));
                let mut collection = match kept {
                    Some(kept) => Collection::open_again(&in_tab, spot, this, kept, again),
                    None => Collection::open(&in_tab, spot, this),
                };
                if again {
                    // It comes back as it was: the default view is for what is opened.
                    collection.be_settled();
                }
                Content::Collection(Box::new(collection))
            }
            SpotKind::Document => {
                let mut document = Document::open(&in_tab, spot, this);
                if let Some(before) = section {
                    document.section = before.section;
                    document.open = before.open;
                }
                Content::Document(Box::new(document))
            }
        };
        self.tabs.insert(tab, content);
    }

    fn open(
        &mut self,
        engine: &Reader,
        workspace: &mut Workspace,
        spot: &Spot,
        new_tab: bool,
        project: &str,
    ) {
        let (tab, _) = workspace.open(Visit::at(spot.place()), new_tab);
        let there = workspace.tab(tab).is_some_and(|tab| tab.loaded())
            // Its query is on its way, and what it reads is said once it is there.
            || self.remembered.is_awaited(tab, spot);
        if !there {
            self.load(engine, workspace, tab, project, false);
        }
    }

    /// Opens a tab of its own for `spot` that shows `query`.
    fn open_with(
        &mut self,
        engine: &Reader,
        workspace: &mut Workspace,
        spot: Spot,
        query: &Query,
        project: &str,
    ) -> bool {
        let Some(this) = DatabaseName::new(project, &spot.database) else {
            return false;
        };
        let edition = self.edition(&spot);
        let (tab, _) = workspace.open(Visit::at(spot.place()), true);
        workspace.set_loaded(tab, true);
        let engine = engine.in_tab(tab);
        let collection = Collection::open_with(&engine, spot, this, query, edition);
        self.tabs
            .insert(tab, Content::Collection(Box::new(collection)));
        true
    }

    /// Does what the user asked. Whether it leads to a tab.
    pub(super) fn perform(
        &mut self,
        reading: Reading,
        invoker: &Invoker,
        workspace: &mut Workspace,
        connections: &Connections,
    ) -> bool {
        self.follow_leads(workspace, connections);
        // What the navigator asks for is no tab's: only a tab's own requests name one (PRD-050).
        let engine = &Reader::new(invoker, &self.endings, &self.sizes, &self.waits);
        let project = |id: &str| connections.get(id).map(|view| view.project_id.clone());
        let project_of = |workspace: &Workspace, tab: TabId| {
            let tab = workspace.tab(tab)?;
            project(&tab.visit().place.connection)
        };
        let of_tab = |tab: TabId| engine.in_tab(tab);
        if let Some(why) = self.why_away(&reading, workspace, connections) {
            self.writing.say(Status::Warning, away::nothing_done(&why));
            return false;
        }
        let to_results = (engine, invoker);
        if let Some(leads) = self.perform_on_results(&reading, to_results, workspace, connections) {
            return leads;
        }
        match reading {
            // Such a tab is not there any more.
            Reading::ChooseTargets(_)
            | Reading::RunOnTargets(_)
            | Reading::MoreOf(..)
            | Reading::ReadTarget(..)
            | Reading::StartAfter(..) => {}
            Reading::Browse(id) => {
                if let Some(view) = connections.get(&id) {
                    self.browse(engine, view);
                }
            }
            Reading::ToggleService(id) => {
                if !self.services.remove(&id)
                    && let Some(view) = connections.get(&id)
                {
                    self.browse(engine, view);
                }
            }
            Reading::ListDatabases(id) => {
                if connections.get(&id).is_some_and(is_offered) {
                    self.services.insert(id.clone());
                    self.list_databases(engine, &id);
                }
            }
            Reading::Open(ref spot) | Reading::OpenInNewTab(ref spot) => {
                let new_tab = matches!(reading, Reading::OpenInNewTab(_));
                if let Some(project) = project(&spot.connection) {
                    self.open(engine, workspace, spot, new_tab, &project);
                    return true;
                }
            }
            Reading::OpenTyped(spot) => {
                let known = self
                    .databases
                    .get(&spot.connection)
                    .is_some_and(|databases| databases.get(&spot.database).is_some());
                if !known && spot.database != words::default_id() {
                    self.typed.insert(spot.clone());
                }
                if let Some(project) = project(&spot.connection) {
                    self.open(engine, workspace, &spot, false, &project);
                    // As a press on it in the navigator does.
                    self.open.insert(spot);
                    return true;
                }
            }
            Reading::Toggle(spot) => {
                if !self.open.remove(&spot) {
                    self.list_once(engine, &spot, None);
                    self.open.insert(spot);
                }
            }
            Reading::List(spot, asks) => self.list(engine, &spot, asks),
            Reading::More(spot, asks) => {
                let (listed, engine) = self.asking(engine, &spot, asks);
                listed.more(&engine);
            }
            Reading::ListAgain(spot, asks) => {
                let (listed, engine) = self.asking(engine, &spot, asks);
                listed.again(&engine);
            }
            Reading::StopListing(spot) => {
                if let Some(listed) = self.listed.get_mut(&spot) {
                    listed.stop();
                }
            }
            Reading::Clear(tab) => {
                if self.tabs.contains_key(&tab) {
                    self.put_away(tab);
                    workspace.set_loaded(tab, false);
                }
            }
            Reading::Load(tab) => {
                // What it reads is said, and not known yet.
                let shown = workspace.tab(tab);
                let shown = shown.and_then(|tab| Spot::of(&tab.visit().place));
                if shown.is_some_and(|spot| self.remembered.is_coming(tab, &spot)) {
                    return false;
                }
                if let Some(project) = project_of(workspace, tab) {
                    self.load(engine, workspace, tab, &project, true);
                }
            }
            Reading::ReadQueryAgain(tab) => {
                let shown = workspace.tab(tab);
                if let Some(spot) = shown.and_then(|tab| Spot::of(&tab.visit().place)) {
                    self.remembered.ask_again(invoker, tab, &spot);
                }
            }
            Reading::Refresh(tab) => self.refresh(engine, workspace, tab),
            Reading::MoreInTab(tab) => {
                if let Some(collection) = self.collection_mut(tab) {
                    collection.more(&of_tab(tab));
                }
            }
            Reading::PreviousInTab(tab) => {
                if let Some(collection) = self.collection_mut(tab) {
                    collection.previous();
                }
            }
            Reading::Tree(tab, deed) => {
                let engine = of_tab(tab);
                let Some(collection) = self.collection_mut(tab) else {
                    return false;
                };
                let said = match deed {
                    TreeDeed::Load(place, node) => {
                        collection.load_below(&engine, place.as_ref(), &node);
                        None
                    }
                    TreeDeed::ExpandAll(place, node, limit) => {
                        collection.expand_all(&engine, place, node, limit)
                    }
                    TreeDeed::GoOn(go_on) => collection.go_on_expanding(&engine, go_on),
                    TreeDeed::Stop => collection
                        .stop_below()
                        .then(|| tr!("Loading was stopped. What was loaded stays.")),
                };
                if let Some(said) = said {
                    self.writing.say(Status::Info, said);
                }
            }
            Reading::Panel(tab, level) => {
                if let Some(collection) = self.collection_mut(tab) {
                    collection.load_panel(&of_tab(tab), level);
                }
            }
            Reading::Again(tab) => match self.tabs.get_mut(&tab) {
                Some(Content::Collection(collection)) => collection.again(&of_tab(tab)),
                _ => self.refresh(engine, workspace, tab),
            },
            Reading::Stop(tab) => match self.tabs.get_mut(&tab) {
                Some(Content::Collection(collection)) => collection.stop(),
                Some(Content::Document(document)) => document.stop(),
                None => {}
            },
            Reading::ShowMissing(tab, show) => {
                if let Some(collection) = self.collection_mut(tab) {
                    collection.set_show_missing(&of_tab(tab), show);
                }
            }
            Reading::Run(tab) => self.begin(engine, Then::Run(tab)),
            Reading::RunFilter(tab) => {
                let edition = self.edition_in(tab);
                if let Some(collection) = self.collection_mut(tab)
                    && collection.take_filter(edition)
                {
                    self.begin(engine, Then::Run(tab));
                }
            }
            Reading::SortOnServer(tab, keys) => {
                let edition = self.edition_in(tab);
                if let Some(collection) = self.collection_mut(tab)
                    && collection.take_order(&keys, edition)
                {
                    self.begin(engine, Then::Run(tab));
                }
            }
            Reading::Arrange(tab, spot, how) => {
                if let Some(laid) = self.laid_at(tab, spot.as_ref())
                    && let Some(change) = laid.arranged_as(how)
                {
                    // The columns of a saved view are the tab's own (UX-101), and those of rows of
                    // several patterns.
                    let own = laid.is_own();
                    let Some(table) = self.arranges_at(tab, spot.as_ref()) else {
                        return false;
                    };
                    table.be_settled();
                    let pattern = table.pattern().filter(|_| !own);
                    let Some(pattern) = pattern else {
                        table.lay(Some(change.layout));
                        return false;
                    };
                    self.layouts.put(&pattern, change);
                    self.lay_out(engine);
                }
            }
            Reading::Views(deed) => self.do_to_views(invoker, engine, deed),
            Reading::Calculate(tab) => self.begin(engine, Then::Calculate(tab)),
            Reading::CalculateAgain(tab) => {
                if let Some(collection) = self.collection_mut(tab) {
                    collection.calculate_again(&of_tab(tab));
                }
            }
            Reading::StopCalculating(tab) => {
                if let Some(collection) = self.collection_mut(tab) {
                    collection.totals_mut().stop();
                }
            }
            Reading::HideTotals(tab) => {
                if let Some(collection) = self.collection_mut(tab) {
                    collection.totals_mut().hide();
                }
            }
            Reading::CountShown(tab) => {
                if let Some(collection) = self.collection_mut(tab) {
                    collection.count_shown(&of_tab(tab));
                }
            }
            Reading::Count(spot) => {
                if let Some(this) = project(&spot.connection)
                    .and_then(|project| DatabaseName::new(&project, &spot.database))
                {
                    self.counts.ask(engine, spot, this);
                }
            }
            Reading::StopCounting(spot) => self.counts.stop(&spot),
            Reading::RunThere(tab) => {
                let edition = self.edition_in(tab);
                let checked = self
                    .collection(tab)
                    .map(|collection| collection.builder.checked(edition));
                if let Some(checked) = checked
                    && let (Some(query), Some(there)) = (&checked.query, &checked.elsewhere)
                    && let Some(project) = project(&there.connection)
                {
                    let mut query = query.clone();
                    // The tab is of that database now.
                    query.database = None;
                    let there = there.clone();
                    let tab = self.write_in(workspace, None, there, &query, None, None, &project);
                    if let Some(tab) = tab {
                        self.begin(engine, Then::Run(tab));
                    }
                    return tab.is_some();
                }
            }
            Reading::StartAfterNamed(document) => {
                let above = document.path().and_then(|path| path.rsplit_once('/'));
                let there = above.map(|(above, _)| document.at(above));
                if let Some(there) = there
                    && document.kind() == SpotKind::Document
                    && let Some(project) = project(&document.connection)
                    && let Some(this) = DatabaseName::new(&project, &document.database)
                {
                    let edition = self.edition(&there);
                    let collection = Collection::new(there.clone(), this);
                    match collection.starting_after_fields(&document, Map::new(), edition) {
                        Ok(query) => {
                            let into =
                                self.write_in(workspace, None, there, &query, None, None, &project);
                            return into.is_some();
                        }
                        Err(why) => {
                            self.refuses(Some(why));
                        }
                    }
                }
            }
            Reading::OpenGroup(spot) => {
                if let Some(project) = project(&spot.connection)
                    && let Some(target) = Target::group(Vec::new(), spot.id())
                {
                    let there = spot.at(spot.id());
                    let query = Query::new(target);
                    return self.open_with(engine, workspace, there, &query, &project);
                }
            }
            Reading::Back(tab) => {
                let _ = workspace.back(tab);
                return true;
            }
            Reading::Forward(tab) => {
                let _ = workspace.forward(tab);
                return true;
            }
            Reading::Answer(Asker::Tab(tab), go_on) => {
                if let Some(collection) = self.collection_mut(tab) {
                    collection.answer(&of_tab(tab), go_on);
                }
            }
            Reading::Answer(Asker::Listing(spot), go_on) => {
                if let Some(listed) = self.listed.get_mut(&spot) {
                    listed.answer(&in_tab(engine, listed.asked_by), go_on);
                }
            }
            Reading::Settle(go_on) => return self.settle(engine, workspace, connections, go_on),
            Reading::ShowRuns(tab, show) => {
                if let Some(collection) = self.collection_mut(tab) {
                    collection.looks.runs = show;
                    collection.builder.open = true;
                }
            }
            // They need the file picker, which the front has.
            Reading::SaveFile(_) | Reading::OpenFile | Reading::DocumentFile(_) => {}
            Reading::Import(go_on) => self.answer_import(invoker, go_on),
            Reading::Library(deed) => self.do_deed(invoker, workspace, connections, deed),
            Reading::Delete(true) => self.library.confirm_delete(invoker),
            Reading::Delete(false) => self.library.removing = None,
            Reading::Save { replace } => self.library.confirm_save(invoker, replace),
            Reading::StopSaving => self.library.saving = None,
            Reading::ResetMeter(id) => self.meter.reset(engine, &id),
            Reading::SaveTyped(spot) => self.save(engine, spot),
            Reading::Write(deed) => {
                // An offer that was made for everything stays one, whatever is selected by now.
                let all_of = match &deed {
                    WriteDeed::Delete(tab, _, among, _, of) => Some((*tab, *among, of)),
                    WriteDeed::ChangeMany(tab, wish) => Some((*tab, wish.among, &wish.of)),
                    _ => None,
                };
                let all_of = all_of.filter(|(_, among, _)| among.is_everything());
                if all_of.is_some() || matches!(deed, WriteDeed::Answer(..)) {
                    // What has arrived decides, though it was not drawn yet (SEC-061).
                    if self.take_in(engine) {
                        self.meter.note();
                    }
                    self.judge_everything();
                }
                // It goes where it was asked for, and nowhere else.
                if let WriteDeed::Paste(tab, pasted) = &deed {
                    let there = self.collection(*tab).and_then(Collection::place_in_use);
                    if there.as_ref() != Some(&pasted.at.collection) {
                        self.writing.say(Status::Warning, pasting::elsewhere());
                        return false;
                    }
                }
                let all = all_of.and_then(|(tab, among, of)| self.loaded(tab, among, of.as_ref()));
                if all_of.is_some() && all.is_none() {
                    // Without its result it cannot be judged.
                    self.writing.say(Status::Warning, writing::not_shown());
                    return false;
                }
                if self.refuses(all.as_ref().and_then(|all| all.why.clone())) {
                    return false;
                }
                let mut writing = std::mem::take(&mut self.writing);
                if let WriteDeed::CreateNew(tab, new) = deed {
                    writing.make_new(engine, connections, tab, &new, self.edition(new.spot()));
                    self.writing = writing;
                    return false;
                }
                writing.perform(deed, engine, connections, all, |tab, spot| {
                    self.held(tab, spot)
                });
                self.writing = writing;
            }
            Reading::Peek { spot, line, told } => {
                let tab = workspace.focused_tab().map(|tab| tab.id());
                // What the tab holds is shown while its connection cannot be read, too.
                let this = connections
                    .known(&spot.connection)
                    .and_then(|view| DatabaseName::new(&view.project_id, &spot.database));
                if let (Some(tab), Some(this), SpotKind::Document) = (tab, this, spot.kind()) {
                    let found = self.known_in(tab, line, &spot);
                    let reads = found.is_none() && told;
                    self.peeks = self.peeks.wrapping_add(1);
                    self.peek = Peek::document(workspace, self.peeks, (spot, this), found);
                    if reads {
                        self.read_peek(engine);
                    }
                }
            }
            Reading::PeekSaved(id) => {
                self.peeks = self.peeks.wrapping_add(1);
                self.peek = Peek::saved(workspace, self.peeks, invoker, &id);
            }
            Reading::ReadPeek => self.read_peek(engine),
            Reading::StopPeek => {
                if let Some(peek) = &mut self.peek {
                    peek.stop();
                }
            }
            Reading::ClosePeek => self.peek = None,
            Reading::OpenPeeked => match self.peek.take().map(Peek::into_shows) {
                Some(Shows::Document(document)) => {
                    let spot = document.spot().clone();
                    if let Some(project) = project(&spot.connection) {
                        self.promote(engine, workspace, *document, &project);
                        return true;
                    }
                }
                Some(Shows::Saved(saved)) => {
                    let front = in_front(workspace);
                    self.library.open_saved(invoker, &saved.id, false, front);
                }
                None => {}
            },
        }
        false
    }

    /// Reads what is peeked at: one read, of the tab in front when that shows its connection, in one
    /// of its targets when it has several (PRD-050).
    fn read_peek(&mut self, engine: &Reader) {
        let Some(peek) = &mut self.peek else {
            return;
        };
        let (tab, place) = peek.over();
        let spot = peek.shown_document().map(Document::spot);
        let counts = spot.is_some_and(|spot| {
            let result = self.results.get(tab);
            let mut lines = result.into_iter().flat_map(Several::lines);
            place.connection == spot.connection
                || lines.any(|line| {
                    let goal = &line.goal;
                    goal.connection == spot.connection && goal.database == spot.database
                })
        });
        let engine = if counts {
            engine.in_tab(*tab)
        } else {
            engine.clone()
        };
        peek.read(&engine);
    }

    /// Opens the document that was peeked at in a tab, which reads it only when the peek did not.
    fn promote(
        &mut self,
        engine: &Reader,
        workspace: &mut Workspace,
        document: Document,
        project: &str,
    ) {
        let spot = document.spot().clone();
        if document.found().is_none() || document.is_loading() {
            self.open(engine, workspace, &spot, true, project);
            return;
        }
        let (tab, _) = workspace.open(Visit::at(spot.place()), true);
        if workspace.tab(tab).is_some_and(|tab| tab.loaded()) {
            return;
        }
        self.put_away(tab);
        self.remembered.was_loaded(tab);
        self.remembered.forget_scrolled(tab, &spot);
        workspace.set_loaded(tab, true);
        let is_missing = document.is_missing();
        self.tabs.insert(tab, Content::Document(Box::new(document)));
        if is_missing {
            self.list_once(engine, &spot, Some(tab));
        }
    }

    /// Everything that `tab` holds of the collection at `of`, or of its own without one, and what is
    /// said of that now. None when it has no table of that any more.
    fn loaded(&self, tab: TabId, among: Among, of: Option<&Spot>) -> Option<Everything> {
        let collection = self.collection(tab)?;
        let at = of.unwrap_or_else(|| collection.spot()).clone();
        collection.has_loaded(&at).then_some(())?;
        Some(Everything {
            tab,
            why: collection.why_not_among(among, &at),
            among,
            of: collection.spot().clone(),
            at,
        })
    }

    /// What to know before `question` deletes documents of a table that hides some of their fields.
    #[must_use]
    pub fn hidden_note(&self, question: &writing::Question) -> Option<String> {
        let tab = question.deletes_in()?;
        let hidden = self.laid_at(tab, question.of())?.hidden_columns();
        (hidden > 0).then(|| {
            tr!(
                one: "The field in the {count} column that is hidden here is deleted too.",
                other: "The fields in the {count} columns that are hidden here are deleted too.",
                count = hidden
            )
        })
    }

    /// Judges every change of everything again that waits for an answer, by what its tab holds now
    /// (SEC-061). A reason stays with its question, whatever the tab shows meanwhile.
    fn judge_everything(&mut self) {
        let mut writing = std::mem::take(&mut self.writing);
        writing.judge(|all| {
            let collection = self.collection(all.tab);
            let collection = collection.filter(|it| *it.spot() == all.of);
            collection.and_then(|it| it.why_not_among(all.among, &all.at))
        });
        self.writing = writing;
    }

    /// Tells the user why what was asked for is not done.
    pub fn tell(&mut self, text: String) {
        self.writing.say(Status::Warning, text);
    }

    /// Says why nothing is done with everything that `tab` shows, when not everything could be read
    /// (SEC-061). Whether that is so.
    pub fn refuses_all(&mut self, tab: TabId) -> bool {
        let why = match self.several(tab) {
            Some(several) => several.why_not_all(),
            None => self.collection(tab).and_then(Collection::why_not_all),
        };
        self.refuses(why)
    }

    pub(super) fn refuses(&mut self, why: Option<String>) -> bool {
        let refused = why.is_some();
        if let Some(why) = why {
            self.writing.say(Status::Warning, why);
        }
        refused
    }

    /// Saves each of the edits, as the user chose before leaving them. Whether every one could be
    /// sent; otherwise none was.
    pub(super) fn save_edits(
        &mut self,
        invoker: &Invoker,
        connections: &Connections,
        edits: &[u64],
    ) -> bool {
        let engine = Reader::new(invoker, &self.endings, &self.sizes, &self.waits);
        self.writing.save_all(&engine, connections, edits)
    }

    // ----- queries that ask, and queries that are kept -------------------------------------------

    /// Runs or calculates what is written in a tab: at once when it asks for nothing, and
    /// otherwise once it is answered (FS-208).
    fn begin(&mut self, engine: &Reader, then: Then) {
        let (Then::Run(tab) | Then::Calculate(tab)) = then else {
            return;
        };
        let edition = self.edition_in(tab);
        self.questions = self.questions.wrapping_add(1);
        let number = self.questions;
        let Some(collection) = self.collection_mut(tab) else {
            return;
        };
        let checked = collection.builder.checked(edition);
        let Some(query) = checked.runnable() else {
            return;
        };
        if !query.needs_answers() {
            self.send(engine, then, Answers::default());
            return;
        }
        let mut given = collection.answered().cloned().unwrap_or_default();
        // The tab knows the documents above its collection.
        if let Some(ids) = ids_in(query, collection.spot()) {
            given.answers.wildcards.extend(ids.wildcards);
        }
        let (spot, mut this) = (collection.spot().clone(), collection.this().clone());
        // A document that is answered is one of the database that the query reads.
        if let Some(named) = query.database.as_ref()
            && let Some(named) = DatabaseName::new(this.project(), named)
        {
            this = named;
        }
        let asking = Asking::new(then, query.clone(), spot, this, edition, &given, number);
        self.asking = Some(asking);
    }

    fn send(&mut self, engine: &Reader, then: Then, answers: Answers) {
        let (Then::Run(tab) | Then::Calculate(tab)) = then else {
            return;
        };
        let edition = self.edition_in(tab);
        let engine = engine.in_tab(tab);
        if let Some(collection) = self.collection_mut(tab) {
            if matches!(then, Then::Run(_)) {
                collection.run(&engine, edition, answers);
                let spot = collection.spot().clone();
                self.remembered.forget_scrolled(tab, &spot);
            } else {
                collection.calculate(&engine, edition, answers);
            }
        }
    }

    /// The user answered what a query asks for, or does not `go_on`. Whether it leads to a tab.
    fn settle(
        &mut self,
        engine: &Reader,
        workspace: &mut Workspace,
        connections: &Connections,
        go_on: bool,
    ) -> bool {
        if !go_on {
            self.asking = None;
            self.opening = None;
            self.preset = None;
            return false;
        }
        // The answers are to the query that asked, and to no other that came into the tab since.
        if let Some(asking) = &self.asking
            && let Then::Run(tab) | Then::Calculate(tab) = asking.then
            && !self.collection(tab).is_some_and(|collection| {
                let checked = collection.builder.checked(asking.edition);
                *collection.spot() == asking.at && checked.runnable() == Some(asking.query())
            })
        {
            self.asking = None;
            self.library.problem = Some(said(tr!(
                "Nothing was run: the query of the tab changed while it was asked about. Run it \
                 again."
            )));
            return false;
        }
        let Some(answers) = self.asking.as_mut().and_then(Asking::settle) else {
            return false;
        };
        let Some(asking) = self.asking.take() else {
            return false;
        };
        let mut query = asking.query().clone();
        let Some(there) = place_of(&query, &asking.at, &answers) else {
            return false;
        };
        if asking.then == Then::Choose {
            self.choose(query, answers, &there, connections);
            return false;
        }
        let here = there == asking.at || query.target.all_descendants;
        if here && matches!(asking.then, Then::Run(_) | Then::Calculate(_)) {
            self.send(engine, asking.then, answers);
            return false;
        }
        // Another document was named than the one the tab is below: its collection gets a tab.
        let Some(project) = connections.get(&there.connection) else {
            return false;
        };
        let origin = match asking.then {
            Then::Run(tab) | Then::Calculate(tab) => {
                let origin = self.collection(tab).and_then(|it| it.origin().cloned());
                // What is saved for one database is not changed from a tab of another.
                origin.filter(|_| there.database == asking.at.database)
            }
            Then::Open | Then::OpenAndRun | Then::Choose => self.opening.take(),
        };
        let project = &project.project_id;
        let given = (asking.then != Then::Open).then(|| answers.clone());
        // The tab is of that database now.
        query.database = None;
        let tab = self.write_in(workspace, None, there, &query, given, origin, project);
        let Some(tab) = tab else {
            return false;
        };
        let then = match asking.then {
            Then::Run(_) | Then::OpenAndRun => Then::Run(tab),
            Then::Calculate(_) => Then::Calculate(tab),
            Then::Open | Then::Choose => return true,
        };
        self.send(engine, then, answers);
        true
    }

    /// Writes `query` in the tab `into`, or in a new one at `spot`, and sends nothing. Gives the
    /// tab.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one part of what is opened"
    )]
    fn write_in(
        &mut self,
        workspace: &mut Workspace,
        into: Option<TabId>,
        spot: Spot,
        query: &Query,
        answers: Option<Answers>,
        origin: Option<Origin>,
        project: &str,
    ) -> Option<TabId> {
        let tab = match into {
            Some(tab) => tab,
            None => {
                let this = DatabaseName::new(project, &spot.database)?;
                let (tab, _) = workspace.open(Visit::at(spot.place()), true);
                workspace.set_loaded(tab, true);
                let collection = Box::new(Collection::new(spot, this));
                self.tabs.insert(tab, Content::Collection(collection));
                tab
            }
        };
        let collection = self.collection_mut(tab)?;
        collection.looks.runs = false;
        collection.put(query, answers, origin);
        Some(tab)
    }

    fn do_deed(
        &mut self,
        engine: &Invoker,
        workspace: &Workspace,
        connections: &Connections,
        deed: LibraryDeed,
    ) {
        match deed {
            LibraryDeed::ReadAgain => self.library.read_again(),
            LibraryDeed::OpenRun { entry, run } => {
                let front = in_front(workspace);
                self.library.open_run(engine, entry, run, front);
            }
            LibraryDeed::OpenSaved { id, run } => {
                let front = in_front(workspace);
                self.library.open_saved(engine, &id, run, front);
            }
            LibraryDeed::RunOnScope(id) => {
                let front = in_front(workspace);
                self.library.open_on_scope(engine, &id, front);
            }
            LibraryDeed::Delete(what) => self.library.ask_delete(engine, connections, what),
            // They need the file picker, which the front has.
            LibraryDeed::SaveToFile(_) | LibraryDeed::OpenFromFile => {}
            LibraryDeed::Fold(folder) => self.library.fold(folder),
            LibraryDeed::SaveNow(tab) => {
                let edition = self.edition_in(tab);
                let Some(collection) = self.collection(tab) else {
                    return;
                };
                let checked = collection.builder.checked(edition);
                let view = connections.get(&collection.spot().connection);
                if let (Some(query), Some(view)) = (checked.runnable(), view) {
                    let (query, spot) = (query.clone(), collection.spot().clone());
                    let of = (tab, collection.mark().clone());
                    self.library.save_now(engine, of, query, (view, &spot));
                }
            }
            LibraryDeed::SaveChanges(tab) => {
                let edition = self.edition_in(tab);
                let Some(collection) = self.collection(tab) else {
                    return;
                };
                let checked = collection.builder.checked(edition);
                if let (Some(query), Some(origin)) = (checked.runnable(), collection.origin()) {
                    if collection.reads_elsewhere(query, origin) {
                        self.library.problem = Some(said(tr!(
                            "The changes were not saved: the query reads another database now. \
                             Save it as a new query."
                        )));
                        return;
                    }
                    let (query, origin) = (query.clone(), origin.clone());
                    let of = (tab, collection.mark().clone());
                    self.library.save_changes(engine, of, &origin, &query);
                }
            }
            LibraryDeed::Name(what) => {
                let tab = match what {
                    Naming::Written(tab) => Some(tab),
                    _ => workspace.focused_tab().map(|tab| tab.id()),
                };
                let of_tab = tab.and_then(|tab| self.collection(tab));
                let edition = tab.map_or(Edition::Standard, |tab| self.edition_in(tab));
                let written = of_tab.and_then(|it| {
                    let query = it.builder.checked(edition).runnable().cloned()?;
                    Some((query, it.mark().clone()))
                });
                if matches!(what, Naming::Written(_)) && written.is_none() {
                    return;
                }
                let spot = of_tab.map(|it| it.spot().clone());
                let view = spot.as_ref().and_then(|it| connections.get(&it.connection));
                let database = spot.as_ref().map(|it| it.database.clone());
                let databases = match &spot {
                    Some(spot) if matches!(what, Naming::Written(_) | Naming::Run(_)) => {
                        // The one that the query reads, which it may name itself.
                        let named = written.as_ref().and_then(|(it, _)| it.database.as_deref());
                        let here = (&*spot.connection, named.unwrap_or(&spot.database));
                        Picks::known(here, connections, |view| self.known_databases(view))
                    }
                    _ => Picks::none(),
                };
                self.library.name(what, written, view, database, databases);
            }
        }
    }

    /// The databases whose runs a tab shows.
    fn runs_shown(&self) -> HashSet<(String, String)> {
        let mut shown = HashSet::new();
        for content in self.tabs.values() {
            if let Content::Collection(collection) = content
                && collection.looks.runs
            {
                let spot = collection.spot();
                shown.insert((spot.connection.clone(), spot.database.clone()));
            }
        }
        shown
    }

    /// Begins to read the runs and the saved queries that are shown by now. They are on this
    /// device.
    pub(super) fn read_library(&mut self, engine: &Invoker, state: &StoreState) {
        let shown = self.runs_shown();
        self.library.read(engine, state, &shown);
    }

    /// Takes in what the engine did with the runs and the saved queries. Whether a query was
    /// opened, which leads to its tab.
    pub(super) fn follow_library(
        &mut self,
        engine: &Invoker,
        workspace: &mut Workspace,
        connections: &Connections,
        (state, changes): (&StoreState, &Changes),
    ) -> bool {
        let shown = self.runs_shown();
        let asked = self.asking.as_ref().map(|asking| asking.then);
        if let Some(Then::Run(tab) | Then::Calculate(tab)) = asked
            && self.collection(tab).is_none()
        {
            self.asking = None;
        }
        let (found, news) = self
            .library
            .follow(engine, connections, state, changes, &shown);
        for News::Saved(tab, mark, origin) in news {
            // Another query may be in the tab by now (ARC-047), and this one be kept for Back.
            let kept = self.kept.values_mut();
            kept.for_each(|kept| kept.was_saved(&mark, &origin));
            let collection = self.collection_mut(tab);
            if let Some(collection) = collection.filter(|it| Arc::ptr_eq(it.mark(), &mark)) {
                collection.set_origin(Some(origin));
            }
        }
        if self.follow_queries(engine) {
            // Nothing else may wake the interface.
            self.read_library(engine, state);
        }
        let filed = self.follow_files(connections);
        self.follow_document_files();
        let reader = Reader::new(engine, &self.endings, &self.sizes, &self.waits);
        let mut leads = false;
        if let Some(found) = found {
            leads |= self.open_found(&reader, workspace, connections, found);
        }
        if let Some(found) = filed {
            leads |= self.open_found(&reader, workspace, connections, found);
            self.filing.opened = true;
        }
        leads
    }

    /// Opens a query that was kept: in the tab in front when that shows its place and nothing of
    /// the user's would be lost, or else in a new one.
    fn open_found(
        &mut self,
        engine: &Reader,
        workspace: &mut Workspace,
        connections: &Connections,
        found: Found,
    ) -> bool {
        let view = match connections.view(&found.connection) {
            Ok(view) => view,
            Err(why) => {
                self.library.problem =
                    Some(said(tr!("The query was not opened. {why}", why = why)));
                return false;
            }
        };
        let database = found.database;
        let database = database.unwrap_or_else(|| view.default_database.clone());
        let base = Spot::database(&view.id, database);
        let query = found.query;
        if let Some(scope) = found.scope {
            self.preset = Some(scope);
            self.choose_answered(query, base, Answered::default(), connections);
            return false;
        }
        let mut answers = found.answers;
        // The tab in front counts when it is the one the user asked from, unchanged.
        let here = found
            .front
            .filter(|it| in_front(workspace).as_ref() == Some(it));
        let here = here.and_then(|it| Some((it.tab, it.spot?)));
        let here = here.filter(|(_, spot)| {
            spot.connection == base.connection && spot.database == base.database
        });
        let ids = here
            .as_ref()
            .and_then(|(_, spot)| ids_in(&query, spot))
            .filter(|ids| {
                // A run read the documents that it names.
                let given = answers.as_ref().map(|answers| &answers.wildcards);
                given.is_none_or(|it| it.is_empty() || *it == ids.wildcards)
            });
        let (into, there) = match (ids, here) {
            (Some(ids), Some((tab, spot))) => {
                if let Some(answers) = &mut answers {
                    answers.wildcards = ids.wildcards;
                }
                let edition = self.edition(&spot);
                let edited = self.writing.edits().iter();
                let edited = edited.filter(|edit| edit.tab == tab).any(Edit::is_unsaved);
                let into = self.collection(tab);
                let into = into.filter(|it| !edited && it.gives_way(edition));
                (into.map(|_| tab), Some(spot))
            }
            _ => {
                let none = Answers::default();
                let given = answers.as_ref().unwrap_or(&none);
                (None, place_of(&query, &base, given))
            }
        };
        let Some(there) = there else {
            // Which document the collection is below is asked first.
            let Some(this) = DatabaseName::new(&view.project_id, &base.database) else {
                return false;
            };
            self.questions = self.questions.wrapping_add(1);
            let edition = self.edition(&base);
            let number = self.questions;
            let given = answers.map(|answers| Answered::new(&query, answers));
            let given = given.unwrap_or_default();
            let then = if found.run {
                Then::OpenAndRun
            } else {
                Then::Open
            };
            let asking = Asking::new(then, query, base, this, edition, &given, number);
            self.asking = Some(asking);
            self.opening = found.origin;
            return false;
        };
        let origin = found.origin;
        let project = &view.project_id;
        let tab = self.write_in(workspace, into, there, &query, answers, origin, project);
        if let Some(tab) = tab.filter(|_| found.run) {
            self.begin(engine, Then::Run(tab));
        }
        tab.is_some()
    }

    fn refresh(&mut self, engine: &Reader, workspace: &Workspace, tab: TabId) {
        if self.collection(tab).is_some_and(Collection::waits) {
            self.begin(engine, Then::Run(tab));
            return;
        }
        let of_tab = engine.in_tab(tab);
        match self.tabs.get_mut(&tab) {
            Some(Content::Collection(collection)) => {
                // Its automatic count, where it has one, is of the rows from before (FS-202).
                collection.forget_automatic();
                collection.refresh(&of_tab);
            }
            Some(Content::Document(document)) => document.refresh(&of_tab),
            None => {
                let shown = workspace.tab(tab).filter(|tab| tab.loaded());
                if let Some(spot) = shown.and_then(|tab| Spot::of(&tab.visit().place)) {
                    self.list(engine, &spot, Some(tab));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! The state of Firestore over an engine whose ports are fakes: a small Firestore answers, and
    //! every request is remembered.

    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        reason = "test code: a failed unwrap is the report, and the counts are small and fixed"
    )]

    use std::cell::RefCell;
    use std::ops::Range;
    use std::sync::{Arc, Mutex};

    use firecraft_engine::commands::connections::{
        AddEmulator, AddEmulatorParams, Remove, RemoveParams,
    };
    use firecraft_engine::commands::settings::{Set, SetParams};
    use firecraft_engine::commands::store::{Open, OpenParams};
    use firecraft_engine::connections::emulators::EmulatorReach;
    use firecraft_engine::connections::view::Shown;
    use firecraft_engine::firestore::databases::DatabaseView;
    use firecraft_engine::{
        About, BuildInfo, Caller, Command, CredentialHome, Engine, Fencing, Invocation,
        NetworkPorts, Ports, StorePorts, StoreSource, commands,
    };
    use firecraft_model::firestore::{FieldPath, Kind, Value};
    use firecraft_model::{Error, UtcTime};
    use firecraft_ports::fakes::{
        FakeClock, FakeInstanceLock, FakeKeyProtector, FakeKvStore, FakeLogSink, FakeRandom,
        FakeSigner, FakeSpawner, FakeTimeFormat, block_on,
    };
    use firecraft_ports::{
        BodyStream, BoxFuture, CapabilityReport, ConditionalHosts, EgressPolicy, Header,
        HttpClient, HttpRequest, HttpResponse, InstanceGuard, InstanceLock as _, KeyProtector,
        KvStore, Logger, PlatformKind,
    };
    use firecraft_testkit::covers;
    use firecraft_testkit::documents::{Documents, Mood};
    use serde_json::json;

    use super::collection::DataView;
    use super::columns::Arrange;
    use super::document::Found;
    use super::halted::Why;
    use super::spot::{Spot, SpotKind};
    use super::{Asker, Reading, tab_name, words};
    use crate::app::front::{Action, Front, Host};
    use crate::app::layout::LayoutClass;
    use crate::app::workspace::model::TabId;
    use crate::data_views::json_state::JsonForm;
    use crate::data_views::layout::ColumnKey;
    use crate::data_views::rows::More;
    use crate::parity;

    mod arranging;
    mod away;
    mod below;
    mod by_itself;
    mod changed_project;
    mod document_files;
    mod filing;
    mod going;
    mod ids;
    mod kept;
    mod library;
    mod logged;
    mod many;
    mod marked;
    mod metadata;
    mod panels;
    mod pasting;
    mod peeking;
    mod placed;
    mod queries;
    mod returned;
    mod seen_in;
    mod session;
    mod several;
    mod several_columns;
    mod several_filtered;
    mod several_followed;
    mod several_returned;
    mod sheets;
    mod sorting;
    mod tabs;
    mod unread;
    mod viewed;
    mod waits;
    mod writing;

    const SECRET: &str = "held-secret";

    struct Body(Option<Vec<u8>>);

    impl BodyStream for Body {
        fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
            let chunk = self.0.take();
            Box::pin(async move { Ok(chunk) })
        }
    }

    /// The body of an answer whose connection broke off.
    struct Broken;

    impl BodyStream for Broken {
        fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
            Box::pin(async {
                Err(Error::new(
                    firecraft_model::Category::Network,
                    firecraft_model::error_code!("network.connect"),
                ))
            })
        }
    }

    #[derive(Clone, Default)]
    struct Network {
        documents: Arc<Mutex<Documents>>,
        sent: Arc<Mutex<Vec<String>>>,
        /// What becomes of the next commit, whose answer is lost with everything after it: whether
        /// it was applied.
        lost: Arc<Mutex<Option<bool>>>,
        /// What another client writes right after the commit whose answer is lost, when what comes
        /// after it is answered: the path and the fields.
        between: Arc<Mutex<Option<(String, serde_json::Value)>>>,
        /// The text that every request is answered with in place of its answer.
        instead: Arc<Mutex<Option<String>>>,
        /// Whether every answer announces a byte more than an answer with documents may have.
        too_large: Arc<Mutex<bool>>,
        /// How many requests are still answered before the others are refused.
        answers: Arc<Mutex<Option<usize>>>,
        /// The time that each count was asked to be taken at, if any.
        counted_at: Arc<Mutex<Vec<Option<String>>>>,
    }

    impl HttpClient for Network {
        fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
            let url = request.url();
            self.sent.lock().unwrap().push(url.path().to_owned());
            if url.path().ends_with(":runAggregationQuery") {
                let body: serde_json::Value = serde_json::from_slice(request.body()).unwrap();
                let at = body.get("readTime").and_then(|at| at.as_str());
                self.counted_at.lock().unwrap().push(at.map(str::to_owned));
            }
            let mut documents = self.documents.lock().unwrap();
            if let Some(left) = &mut *self.answers.lock().unwrap() {
                if *left == 0 {
                    documents.mood = Mood::Refuses;
                }
                *left = left.saturating_sub(1);
            }
            if *self.too_large.lock().unwrap() {
                let length = Header::new("content-length", "67108865").unwrap();
                return Box::pin(async move {
                    Ok(HttpResponse {
                        status: 200,
                        headers: vec![length],
                        body: Box::new(Body(Some(b"[]".to_vec()))),
                    })
                });
            }
            if let Some(text) = self.instead.lock().unwrap().clone() {
                return Box::pin(async move {
                    Ok(HttpResponse {
                        status: 200,
                        headers: Vec::new(),
                        body: Box::new(Body(Some(text.into_bytes()))),
                    })
                });
            }
            if Documents::is_commit(url.path())
                && let Some(applied) = self.lost.lock().unwrap().take()
            {
                if applied {
                    let _ = documents.serve(url.path(), url.query(), request.body());
                }
                match self.between.lock().unwrap().take() {
                    Some((path, fields)) => documents.change("(default)", &path, fields),
                    None => documents.mood = Mood::Refuses,
                }
                return Box::pin(async move {
                    Ok(HttpResponse {
                        status: 200,
                        headers: Vec::new(),
                        body: Box::new(Broken),
                    })
                });
            }
            let (status, body) = documents.serve(url.path(), url.query(), request.body());
            let body = Box::new(Body(Some(body.into_bytes())));
            Box::pin(async move {
                Ok(HttpResponse {
                    status,
                    headers: Vec::new(),
                    body,
                })
            })
        }
    }

    #[derive(Clone, Default)]
    struct Source(FakeKvStore, FakeKeyProtector);

    impl StoreSource for Source {
        fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
            Box::pin(async { FakeInstanceLock::new().try_acquire().await })
        }

        fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
            let kv: Arc<dyn KvStore> = Arc::new(self.0.clone());
            Box::pin(async move { Ok(kv) })
        }

        fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
            Ok(Arc::new(self.1.clone()))
        }
    }

    struct Quiet;

    impl firecraft_engine::Notify for Quiet {
        fn notify(&self) {}
    }

    struct Rig {
        front: Front,
        spawner: FakeSpawner,
        network: Network,
        engine: Engine,
        connection: String,
        kv: FakeKvStore,
        keys: FakeKeyProtector,
        clock: FakeClock,
        log: FakeLogSink,
        /// The records of the log that commands of the tests' own wrote, and of no action.
        own: RefCell<Vec<Range<usize>>>,
        /// The commands that the next settling sends too ([`Rig::also_sends`]).
        also: Vec<&'static str>,
        /// The actions whose commands were not compared yet.
        asked: Vec<Action>,
    }

    impl Rig {
        fn new() -> Self {
            let mut rig = Self::over(
                Network::default(),
                FakeKvStore::default(),
                FakeKeyProtector::new(),
            );
            rig.connection = rig.add_emulator("demo-project", "Here");
            rig.settle();
            rig.act(Action::OpenConnection(rig.connection.clone()));
            rig.forget();
            rig
        }

        /// Saves a connection to emulators, which is not opened. Gives its ID.
        fn add_emulator(&self, project: &str, name: &str) -> String {
            self.call::<AddEmulator>(AddEmulatorParams {
                project_id: Some(project.to_owned()),
                name: Some(name.to_owned()),
                firestore: Some(String::from("127.0.0.1:8080")),
                ..Default::default()
            })
            .connection
            .unwrap()
            .id
        }

        /// The app started again over what this one saved.
        fn started_again(&self) -> Self {
            let mut rig = Self::over(self.network.clone(), self.kv.clone(), self.keys.clone());
            rig.connection.clone_from(&self.connection);
            rig.forget();
            rig.settle();
            rig
        }

        fn over(network: Network, kv: FakeKvStore, keys: FakeKeyProtector) -> Self {
            let spawner = FakeSpawner::new();
            let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
            let log = FakeLogSink::new();
            let policy = EgressPolicy::with_conditional(ConditionalHosts::fillable());
            let engine = Engine::with_network(
                commands::registry(About {
                    build: BuildInfo {
                        version: "9.8.7",
                        commit: "0123456789abcdef0123456789abcdef01234567",
                        date: "2026-12-19",
                    },
                    platform: PlatformKind::Desktop,
                    capabilities: CapabilityReport::new(),
                })
                .unwrap(),
                Ports {
                    spawner: Arc::new(spawner.clone()),
                    clock: Arc::new(clock.clone()),
                    logger: Logger::new(Arc::new(log.clone()), Arc::new(clock.clone())),
                },
                Some(StorePorts {
                    source: Arc::new(Source(kv.clone(), keys.clone())),
                    random: Arc::new(FakeRandom::with_seed(3)),
                    clock: Arc::new(clock.clone()),
                    fencing: Fencing::Exclusive,
                    credentials: CredentialHome::Vault,
                }),
                Some(NetworkPorts {
                    http: Arc::new(network.clone()),
                    signer: Arc::new(FakeSigner::new()),
                    policy,
                    google: None,
                    gcloud: None,
                    emulators: EmulatorReach::without_locators(PlatformKind::Desktop),
                }),
                None,
            );
            let front = Front::new(
                Host {
                    platform: PlatformKind::Desktop,
                    capabilities: CapabilityReport::new(),
                    engine: engine.by(Caller::Interface),
                    spawner: Arc::new(spawner.clone()),
                    files: None,
                    opener: None,
                    storage: None,
                    clock: Arc::new(clock.clone()),
                    time_format: Arc::new(FakeTimeFormat::default()),
                    browser: None,
                    not_canonical: None,
                    origin: None,
                    take_over: None,
                },
                Arc::new(Quiet),
            );
            let rig = Self {
                front,
                spawner,
                network,
                engine,
                connection: String::new(),
                kv,
                keys,
                clock,
                log,
                own: RefCell::default(),
                also: Vec::new(),
                asked: Vec::new(),
            };
            rig.call::<Open>(OpenParams {});
            rig
        }

        /// A rig whose collection `users` has `count` documents.
        fn with_users(count: usize) -> Self {
            let rig = Self::new();
            for at in 0..count {
                rig.put(
                    &format!("users/u{at:04}"),
                    json!({"n": {"integerValue": (count - at).to_string()}}),
                );
            }
            rig
        }

        fn put(&self, path: &str, fields: serde_json::Value) {
            self.network
                .documents
                .lock()
                .unwrap()
                .put("(default)", path, fields);
        }

        fn put_in(&self, database: &str, path: &str) {
            let mut documents = self.network.documents.lock().unwrap();
            documents.put(database, path, json!({}));
        }

        fn mood(&self, mood: Mood) {
            self.network.documents.lock().unwrap().mood = mood;
        }

        fn call<C: Command>(&self, params: C::Params) -> C::Output {
            self.by_the_test(|| {
                let mut running = self.engine.by(Caller::Interface).call::<C>(params);
                self.spawner.run_until_stalled();
                block_on(running.outcome()).unwrap().unwrap()
            })
        }

        /// Sends a command of the test's own, confirmed with `given`.
        fn sends_itself<C: Command>(
            &self,
            caller: Caller,
            params: C::Params,
            given: &str,
        ) -> Invocation<C::Output> {
            self.by_the_test(|| {
                let engine = self.engine.by(caller);
                let running = engine.call_confirming::<C>(params, vec![given.to_owned()]);
                self.spawner.run_until_stalled();
                running
            })
        }

        /// The next settling also does what `command` is for, which no action asked for: the
        /// buttons of some dialogs ask the engine themselves.
        fn also_sends(&mut self, command: &'static str) {
            self.also.push(command);
        }

        /// Runs `work`, whose commands are the test's own.
        fn by_the_test<T>(&self, work: impl FnOnce() -> T) -> T {
            // What was asked for before is not the test's own.
            self.spawner.run_until_stalled();
            let from = self.log.records().len();
            let done = work();
            let own = from..self.log.records().len();
            self.own.borrow_mut().push(own);
            done
        }

        fn settle(&mut self) {
            self.follow();
            // What waits for a pause in typing or for more changes is let through.
            use crate::tokens::data::{ACTIVITY_CHANGES, ACTIVITY_TYPING};
            // The last is what is left of the longer one once the shorter one is over.
            let between = ACTIVITY_TYPING.saturating_sub(ACTIVITY_CHANGES);
            let pauses = [ACTIVITY_TYPING, ACTIVITY_CHANGES, between];
            let clock = self.clock.clone();
            let next = || clock.nearest_sleeper();
            // So is the pause before the open tabs are saved.
            while let Some(left) = next().filter(|left| {
                pauses.contains(left) || self.front.session.due_in(self.front.now()) == Some(*left)
            }) {
                clock.advance(left);
                self.follow();
            }
            self.compare();
        }

        /// Compares the commands that were sent since the last time with the rows that the actions
        /// asked for since then have in the table of ARC-034. Without an action there is nothing to
        /// compare.
        fn compare(&mut self) {
            self.asked.extend(self.front.take_performed());
            let asked = std::mem::take(&mut self.asked);
            let own = self.own.take();
            let also = std::mem::take(&mut self.also);
            let sent: Vec<_> = (self.log.records().iter().enumerate())
                .filter(|(at, _)| !own.iter().any(|own| own.contains(at)))
                .filter(|(_, record)| record.message().as_str() == "command started")
                .filter_map(|(_, record)| record.command())
                .filter(|id| !also.contains(&id.as_str()))
                .collect();
            self.log.clear();
            if !asked.is_empty() {
                let unnamed = parity::unnamed(&asked, sent.iter().map(|id| id.as_str()));
                assert_eq!(
                    unnamed,
                    Vec::<&str>::new(),
                    "no row of {asked:?} names them"
                );
            }
        }

        /// Everything that needs no time.
        fn follow(&mut self) {
            for _ in 0..12 {
                self.wakes();
            }
        }

        fn wakes(&mut self) {
            self.spawner.run_until_stalled();
            self.front.follow();
            // What was sent before anything was asked for is no action's: the start sends some.
            self.asked.extend(self.front.take_performed());
            if self.asked.is_empty() {
                self.log.clear();
                self.own.borrow_mut().clear();
            }
        }

        fn act(&mut self, action: Action) {
            self.front.perform(action, LayoutClass::Expanded);
            self.settle();
        }

        fn read(&mut self, reading: Reading) {
            self.act(Action::Firestore(reading));
        }

        /// Asks, and answers nothing yet.
        fn ask(&mut self, reading: Reading) {
            self.front
                .perform(Action::Firestore(reading), LayoutClass::Expanded);
        }

        /// Answers the next `count` requests, and refuses those after them.
        fn refuse_after(&self, count: usize) {
            self.mood(Mood::Answers);
            *self.network.answers.lock().unwrap() = Some(count);
        }

        fn answer_all(&self) {
            *self.network.answers.lock().unwrap() = None;
            self.mood(Mood::Answers);
        }

        fn set(&self, key: &str, value: impl Into<serde_json::Value>) {
            let params = SetParams {
                key: key.to_owned(),
                value: value.into(),
            };
            // Raising a limit asks for its name.
            let mut running = self.sends_itself::<Set>(Caller::Interface, params, key);
            let _ = block_on(running.outcome()).unwrap().unwrap();
        }

        fn why(&self, tab: TabId) -> Option<Why> {
            let collection = self.front.firestore.collection(tab).unwrap();
            let halted = collection.halted().or(collection.not_refreshed());
            halted.map(|halted| halted.why)
        }

        fn no(&mut self, tab: TabId) {
            let question = self.front.firestore.question(Some(tab)).unwrap();
            self.read(Reading::Answer(question.asker, false));
        }

        fn root(&self) -> Spot {
            Spot::database(&self.connection, "(default)")
        }

        fn open(&mut self, path: &str) -> TabId {
            self.read(Reading::Open(self.root().at(path)));
            self.front.firestore_tab().unwrap().0
        }

        fn forget(&self) {
            self.network.sent.lock().unwrap().clear();
        }

        fn sent(&self) -> usize {
            self.network.sent.lock().unwrap().len()
        }

        /// The documents that are shown in `tab` and were not deleted since.
        fn there(&self, tab: TabId) -> Vec<String> {
            let collection = self.front.firestore.collection(tab).unwrap();
            let rows = collection.order().iter();
            let rows = rows.map(|at| collection.rows().get(at).unwrap());
            let rows = rows.filter(|row| !row.is_deleted());
            rows.map(|row| row.id.clone()).collect()
        }

        fn ids(&self, tab: TabId) -> Vec<String> {
            let collection = self.front.firestore.collection(tab).unwrap();
            let rows = collection.rows();
            collection
                .order()
                .iter()
                .map(|at| rows.get(at).unwrap().id.clone())
                .collect()
        }
    }

    #[test]
    fn a_spot_knows_its_kind_its_trail_and_its_tab() {
        covers!("FS-007");
        let root = Spot::database("c", "(default)");
        let orders = root.at("users/ada/orders");
        assert_eq!(root.kind(), SpotKind::Database);
        assert_eq!(orders.kind(), SpotKind::Collection);
        assert_eq!((orders.id(), root.id()), ("orders", "(default)"));
        let kinds: Vec<_> = orders.trail().iter().map(Spot::kind).collect();
        assert_eq!(kinds.len(), 4);
        assert_eq!(kinds[2], SpotKind::Document);
        for spot in orders.trail() {
            assert_eq!(Spot::of(&spot.place()), Some(spot));
        }
    }

    #[test]
    fn an_emulator_offers_the_default_database_and_says_that_it_makes_any() {
        covers!("FS-173");
        let mut rig = Rig::new();
        rig.read(Reading::Browse(rig.connection.clone()));
        let databases = rig.front.firestore.databases(&rig.connection).unwrap();
        assert_eq!(databases.all().len(), 1);
        assert!(databases.note().unwrap().contains("mistyped"));
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn collections_and_documents_unfold_a_page_at_a_time_and_only_when_asked() {
        covers!("FS-005");
        let mut rig = Rig::with_users(1);
        for at in 0..120 {
            rig.put(&format!("c{at:03}/one"), json!({}));
        }
        rig.put("users/u0000/orders/first", json!({}));
        let root = rig.root();
        rig.read(Reading::Toggle(root.clone()));
        assert_eq!(rig.sent(), 1);
        let listed = rig.front.firestore.listed(&root).unwrap();
        assert_eq!((listed.entries().len(), listed.more_exist()), (100, true));
        rig.read(Reading::More(root.clone(), None));
        let listed = rig.front.firestore.listed(&root).unwrap();
        assert_eq!((listed.entries().len(), listed.more_exist()), (121, false));

        for (path, below) in [
            ("users", "users/u0000"),
            ("users/u0000", "users/u0000/orders"),
        ] {
            rig.read(Reading::Toggle(root.at(path)));
            let listed = rig.front.firestore.listed(&root.at(path)).unwrap();
            assert_eq!(listed.entries()[0].spot, root.at(below));
        }
        // Folding and unfolding again reads nothing.
        let sent = rig.sent();
        rig.read(Reading::Toggle(root.clone()));
        rig.read(Reading::Toggle(root));
        assert_eq!(rig.sent(), sent);
    }

    #[test]
    fn a_refused_listing_names_the_permission_and_the_others_stay() {
        covers!("FS-005");
        let mut rig = Rig::with_users(3);
        let root = rig.root();
        rig.read(Reading::Toggle(root.clone()));
        rig.mood(Mood::Refuses);
        rig.read(Reading::Toggle(root.at("users")));
        let failed = rig.front.firestore.listed(&root.at("users")).unwrap();
        let report = &failed.halted().unwrap().report;
        assert!(report.next_step.contains("datastore.entities.list"));
        let kept = rig.front.firestore.listed(&root).unwrap();
        assert_eq!(kept.entries().len(), 1);
        rig.mood(Mood::Answers);
        rig.read(Reading::ListAgain(root.at("users"), None));
        let read = rig.front.firestore.listed(&root.at("users")).unwrap();
        assert_eq!(read.entries().len(), 3);
    }

    #[test]
    fn a_collection_is_read_a_page_at_a_time_and_again_as_far_as_it_was() {
        covers!("FS-012");
        let mut rig = Rig::with_users(120);
        let tab = rig.open("users");
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.rows().len(), 50);
        assert_eq!(collection.more_rows(), More::MayExist);
        assert!(collection.read_times().is_some());
        rig.read(Reading::MoreInTab(tab));
        rig.front
            .firestore
            .collection_mut(tab)
            .unwrap()
            .select([1, 2], Some(1));
        assert_eq!(rig.ids(tab).len(), 100);

        rig.put("users/a-first", json!({}));
        rig.forget();
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.sent(), 2);
        let ids = rig.ids(tab);
        assert_eq!((ids.len(), ids[0].as_str()), (100, "a-first"));
        let collection = rig.front.firestore.collection(tab).unwrap();
        // The selection went with what was selected (UX-207).
        assert!(collection.selected().is_empty() && collection.current().is_none());

        rig.read(Reading::MoreInTab(tab));
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.rows().len(), 121);
        assert_eq!(
            (collection.more_rows(), collection.has_next()),
            (More::None, false)
        );
    }

    #[test]
    fn columns_come_from_the_documents_and_the_loaded_rows_are_sorted_without_reading() {
        covers!("FS-022");
        let mut rig = Rig::new();
        rig.put(
            "c/a",
            json!({"b": {"integerValue": "2"}, "a": {"stringValue": "x"},
            "d": {"integerValue": "4"}}),
        );
        rig.put(
            "c/b",
            json!({"c": {"nullValue": null}, "a": {"integerValue": "1"},
            "d": {"nullValue": null}}),
        );
        rig.put("c/c", json!({"b": {"integerValue": "1"}}));
        let tab = rig.open("c");
        let collection = rig.front.firestore.collection(tab).unwrap();
        let columns: Vec<_> = collection
            .columns()
            .iter()
            .filter(|column| !matches!(column.key, ColumnKey::Metadata(_)))
            .map(|column| (column.name(), column.kind))
            .collect();
        assert_eq!(
            columns,
            [
                (String::from("/"), None),
                (String::from("a"), None),
                (String::from("b"), Some(Kind::Integer)),
                (String::from("d"), Some(Kind::Integer)),
                (String::from("c"), Some(Kind::Null)),
            ]
        );
        assert_eq!(collection.columns()[0].key, ColumnKey::Id);
        rig.forget();
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.sort_loaded(Some(("b", true)));
        // The row without the field is first in both directions, and it says so.
        assert_eq!(collection.sort_notes().len(), 1);
        assert_eq!(collection.sort(), [(String::from("b"), true)]);
        assert_eq!(rig.ids(tab), ["b", "a", "c"]);
        // A selection names documents, not places on the screen.
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.select([0], Some(0));
        collection.sort_loaded(None);
        assert_eq!(collection.current().unwrap().1.id, "b");
        collection.looks.view = DataView::Tree;
        rig.settle();
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn a_late_answer_reaches_no_other_tab_collection_or_connection() {
        covers!("ARC-047");
        let mut rig = Rig::with_users(3);
        rig.put("orders/one", json!({}));
        let root = rig.root();
        let ask = |rig: &mut Rig, reading| {
            rig.front
                .perform(Action::Firestore(reading), LayoutClass::Expanded);
        };
        // Asked for, and left for another collection in the same tab before the answer came.
        ask(&mut rig, Reading::Open(root.at("users")));
        let tab = rig.front.firestore_tab().unwrap().0;
        ask(&mut rig, Reading::Open(root.at("orders")));
        assert_eq!(rig.front.firestore_tab().unwrap().0, tab);
        rig.settle();
        assert_eq!(rig.ids(tab), ["one"]);

        // Closed before the answer came: what was not sent yet is not sent any more.
        rig.forget();
        ask(&mut rig, Reading::OpenInNewTab(root.at("users")));
        let second = rig.front.firestore_tab().unwrap().0;
        rig.front
            .perform(Action::CloseTab(second), LayoutClass::Expanded);
        assert!(rig.front.firestore.collection(second).is_none());
        rig.settle();
        assert_eq!(rig.ids(tab), ["one"]);
        assert_eq!(rig.sent(), 0);

        // The connection is removed: nothing of it stays.
        rig.read(Reading::Toggle(root.clone()));
        ask(&mut rig, Reading::Refresh(tab));
        let params = RemoveParams {
            connection: rig.connection.clone(),
        };
        let _removing = rig.sends_itself::<Remove>(Caller::Interface, params, "Here");
        rig.settle();
        assert!(rig.front.firestore.collection(tab).is_none());
        assert!(rig.front.firestore.listed(&root).is_none());
        assert!(rig.front.firestore.databases(&rig.connection).is_none());
    }

    #[test]
    fn going_back_or_reopening_reads_nothing_until_it_is_asked_for() {
        covers!("UX-023");
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        let _ = rig.open("users/u0001");
        rig.forget();
        rig.read(Reading::Back(tab));
        assert!(rig.front.firestore.collection(tab).is_none());
        assert_eq!(rig.sent(), 0);
        rig.read(Reading::Load(tab));
        assert_eq!(rig.ids(tab).len(), 3);
        rig.act(Action::CloseTab(tab));
        rig.act(Action::ReopenTab(0));
        let again = rig.front.firestore_tab().unwrap().0;
        assert!(rig.front.firestore.collection(again).is_none());
        assert_eq!(rig.sent(), 1);
    }

    #[test]
    fn a_document_is_there_is_not_there_or_is_gone() {
        covers!("FS-027");
        let mut rig = Rig::with_users(1);
        let tab = rig.open("users/u0000");
        let document = rig.front.firestore.document(tab).unwrap();
        let row = document.row().unwrap();
        assert_eq!(row.fields.get("n"), Some(&Value::Integer(1)));
        assert!(row.metadata.iter().all(Option::is_some));

        let documents = Arc::clone(&rig.network.documents);
        documents.lock().unwrap().remove("(default)", "users/u0000");
        rig.read(Reading::Refresh(tab));
        let found = |rig: &Rig, tab| match rig.front.firestore.document(tab).unwrap().found() {
            Some(Found::Missing { gone, .. }) => *gone,
            _ => panic!("the document is not there"),
        };
        assert!(found(&rig, tab));
        let tab = rig.open("users/nobody");
        assert!(!found(&rig, tab));

        rig.mood(Mood::Refuses);
        rig.read(Reading::Refresh(tab));
        let document = rig.front.firestore.document(tab).unwrap();
        let next = &document.halted().unwrap().report.next_step;
        assert!(next.contains("datastore.entities.get"));
    }

    #[test]
    fn what_lies_below_a_path_without_a_document_is_listed_with_it() {
        covers!("FS-007", "FS-005");
        let mut rig = Rig::with_users(1);
        rig.put("users/ghost/orders/one", json!({}));
        let below = |rig: &Rig, path: &str| {
            let listed = rig.front.firestore.listed(&rig.root().at(path));
            listed.map(|it| (it.is_read(), it.entries().len()))
        };
        rig.forget();
        rig.open("users/ghost");
        assert_eq!(
            (rig.sent(), below(&rig, "users/ghost")),
            (2, Some((true, 1)))
        );
        rig.open("users/nobody");
        assert_eq!(below(&rig, "users/nobody"), Some((true, 0)));
        // Below one that is there they are listed when the user asks.
        rig.forget();
        rig.open("users/u0000");
        assert_eq!((rig.sent(), below(&rig, "users/u0000")), (1, None));
    }

    #[test]
    fn a_refresh_of_a_path_without_a_document_lists_again_what_lies_below_it() {
        covers!("FS-007", "FS-005");
        let mut rig = Rig::with_users(1);
        rig.put("users/ghost/orders/one", json!({}));
        let ghost = rig.root().at("users/ghost");
        // The document is looked for, and the listing refused.
        rig.refuse_after(1);
        let tab = rig.open("users/ghost");
        let listed = |rig: &Rig| {
            let listed = rig.front.firestore.listed(&ghost).unwrap();
            (listed.halted().is_some(), listed.entries().len())
        };
        assert_eq!(listed(&rig), (true, 0));
        rig.answer_all();
        rig.forget();
        rig.read(Reading::Refresh(tab));
        assert_eq!((rig.sent(), listed(&rig)), (2, (false, 1)));
        rig.put("users/ghost/visits/one", json!({}));
        rig.read(Reading::Refresh(tab));
        assert_eq!(listed(&rig), (false, 2));

        // So it is where the document went since it was read.
        let tab = rig.open("users/u0000");
        rig.put("users/u0000/orders/one", json!({}));
        let documents = Arc::clone(&rig.network.documents);
        documents.lock().unwrap().remove("(default)", "users/u0000");
        rig.read(Reading::Refresh(tab));
        let spot = rig.root().at("users/u0000");
        let listed = rig.front.firestore.listed(&spot).unwrap();
        assert_eq!(listed.entries().len(), 1);
    }

    #[test]
    fn paths_without_documents_are_listed_when_asked_for() {
        covers!("FS-008");
        let mut rig = Rig::with_users(2);
        rig.put("users/ghost/orders/one", json!({}));
        let tab = rig.open("users");
        assert_eq!(rig.ids(tab), ["u0000", "u0001"]);
        rig.read(Reading::ShowMissing(tab, true));
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(rig.ids(tab), ["ghost", "u0000", "u0001"]);
        assert_eq!(
            collection.missing().iter().copied().collect::<Vec<_>>(),
            [0]
        );
        assert!(collection.is_by_listing() && collection.read_times().is_none());
    }

    #[test]
    fn a_read_above_the_limit_waits_for_an_answer() {
        covers!("PRD-015");
        let mut rig = Rig::with_users(40);
        for (key, value) in [
            ("safety.large_read_items", 15),
            ("behavior.firestore_page_size", 10),
        ] {
            let _ = rig.call::<Set>(SetParams {
                key: key.to_owned(),
                value: value.into(),
            });
        }
        let tab = rig.open("users");
        assert!(rig.front.firestore.question(Some(tab)).is_none());
        let asked = |rig: &Rig, tab| {
            let question = rig.front.firestore.question(Some(tab)).unwrap();
            (question.asker, question.read)
        };
        rig.forget();
        rig.read(Reading::MoreInTab(tab));
        let (asker, asks) = asked(&rig, tab);
        assert_eq!((asks.items, asks.up_to), (20, 20));
        assert_eq!(rig.sent(), 0);
        // Not reading leaves what is there.
        rig.read(Reading::Answer(asker.clone(), false));
        assert!(rig.front.firestore.question(Some(tab)).is_none());
        assert_eq!((rig.sent(), rig.ids(tab).len()), (0, 10));

        rig.read(Reading::MoreInTab(tab));
        rig.read(Reading::Answer(asker, true));
        assert_eq!(rig.ids(tab).len(), 20);
        // The next question allows twice what is there, so the page after it asks nothing.
        rig.read(Reading::MoreInTab(tab));
        let (asker, asks) = asked(&rig, tab);
        assert_eq!((asks.items, asks.up_to), (30, 40));
        rig.read(Reading::Answer(asker, true));
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(rig.ids(tab).len(), 40);
        assert!(rig.front.firestore.question(Some(tab)).is_none());

        // The navigator asks as the tab does.
        let users = rig.root().at("users");
        rig.read(Reading::Toggle(users.clone()));
        rig.read(Reading::More(users.clone(), None));
        let (asker, _) = asked(&rig, tab);
        assert_eq!(asker, Asker::Listing(users));
    }

    #[test]
    fn a_first_read_that_was_declined_stopped_or_refused_says_so_and_can_be_asked_again() {
        covers!("PRD-015");
        let mut rig = Rig::with_users(20);
        rig.set("safety.large_read_items", 5);
        let users = rig.root().at("users");
        let tab = rig.open("users");
        rig.no(tab);
        assert_eq!((rig.sent(), rig.why(tab)), (0, Some(Why::Declined)));
        rig.read(Reading::Again(tab));
        assert!(rig.front.firestore.question(Some(tab)).is_some());
        rig.no(tab);

        // The navigator the same.
        let state = |rig: &Rig| {
            let listed = rig.front.firestore.listed(&users).unwrap();
            assert!(!listed.is_loading() && !listed.is_read());
            listed.halted().map(|halted| halted.why)
        };
        rig.read(Reading::Toggle(users.clone()));
        rig.no(tab);
        assert_eq!((rig.sent(), state(&rig)), (0, Some(Why::Declined)));
        rig.set("safety.large_read_items", 1_000);
        rig.ask(Reading::ListAgain(users.clone(), None));
        rig.ask(Reading::StopListing(users.clone()));
        rig.settle();
        assert_eq!(state(&rig), Some(Why::Stopped));
        // It stays unfolded, so that its words and its way on are seen.
        assert!(rig.front.firestore.is_open(&users));
        rig.read(Reading::ListAgain(users.clone(), None));
        let listed = rig.front.firestore.listed(&users).unwrap();
        assert_eq!(
            (listed.entries().len(), listed.halted().is_some()),
            (20, false)
        );

        rig.ask(Reading::Again(tab));
        rig.ask(Reading::Stop(tab));
        assert_eq!(rig.why(tab), Some(Why::Stopped));
        rig.mood(Mood::Refuses);
        rig.read(Reading::Again(tab));
        assert_eq!(rig.why(tab), Some(Why::Refused));
        rig.mood(Mood::Answers);
        rig.read(Reading::Again(tab));
        assert_eq!((rig.ids(tab).len(), rig.why(tab)), (20, None));
    }

    #[test]
    fn a_refresh_that_brings_nothing_leaves_what_is_there() {
        covers!("FS-012");
        let mut rig = Rig::with_users(120);
        let tab = rig.open("users");
        rig.read(Reading::MoreInTab(tab));
        rig.put("users/a-first", json!({}));
        let stands = |rig: &Rig, why| {
            let ids = rig.ids(tab);
            assert_eq!((ids.len(), ids[0].as_str()), (100, "u0000"));
            let collection = rig.front.firestore.collection(tab).unwrap();
            assert!(collection.has_next() && !collection.is_loading());
            let halted = collection.not_refreshed().unwrap();
            assert_eq!(halted.why, why);
            assert!(halted.report.message.contains("not refreshed"));
        };
        // Refused at once, and refused after the first of its two pages.
        for pages in [0, 1] {
            rig.refuse_after(pages);
            rig.read(Reading::Refresh(tab));
            stands(&rig, Why::Refused);
        }
        rig.answer_all();
        rig.ask(Reading::Refresh(tab));
        rig.ask(Reading::Stop(tab));
        rig.settle();
        stands(&rig, Why::Stopped);
        rig.set("safety.large_read_items", 60);
        rig.read(Reading::Refresh(tab));
        // The first page came; the question is about the second.
        assert_eq!(rig.ids(tab).len(), 100);
        rig.no(tab);
        stands(&rig, Why::Declined);

        // A page read since then does not make the others new.
        rig.set("safety.large_read_items", 1_000);
        rig.read(Reading::MoreInTab(tab));
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(
            (collection.rows().len(), collection.has_next()),
            (120, false)
        );
        assert!(collection.halted().is_none());
        assert_eq!(collection.not_refreshed().unwrap().why, Why::Declined);

        // Asked again, it reads as far as it was.
        rig.read(Reading::Refresh(tab));
        assert_eq!((rig.ids(tab).len(), rig.why(tab)), (121, None));
        assert_eq!(rig.ids(tab)[0], "a-first");
    }

    #[test]
    fn a_listing_that_is_not_refreshed_stays_as_it_was() {
        covers!("FS-012");
        let mut rig = Rig::with_users(120);
        let users = rig.root().at("users");
        rig.read(Reading::Toggle(users.clone()));
        rig.read(Reading::More(users.clone(), None));
        for pages in [0, 1] {
            rig.refuse_after(pages);
            rig.read(Reading::List(users.clone(), None));
            let listed = rig.front.firestore.listed(&users).unwrap();
            assert_eq!((listed.entries().len(), listed.more_exist()), (100, true));
            assert!(
                listed
                    .not_refreshed()
                    .unwrap()
                    .report
                    .message
                    .contains("not refreshed")
            );
        }
        rig.answer_all();
        rig.put("users/a-first", json!({}));
        rig.read(Reading::More(users.clone(), None));
        let listed = rig.front.firestore.listed(&users).unwrap();
        assert!(listed.halted().is_none() && listed.not_refreshed().is_some());
        rig.read(Reading::List(users.clone(), None));
        let listed = rig.front.firestore.listed(&users).unwrap();
        assert_eq!(
            (listed.entries().len(), listed.not_refreshed().is_some()),
            (121, false)
        );
        assert_eq!(listed.entries()[0].spot.id(), "a-first");
    }

    #[test]
    fn paths_without_documents_count_as_shown_only_when_they_are() {
        covers!("FS-008");
        let mut rig = Rig::with_users(20);
        rig.put("users/ghost/orders/one", json!({}));
        let tab = rig.open("users");
        let stands = |rig: &Rig, why| {
            let collection = rig.front.firestore.collection(tab).unwrap();
            assert!(!collection.shows_missing() && !rig.ids(tab).contains(&"ghost".to_owned()));
            let halted = collection.halted().unwrap();
            assert_eq!(halted.why, why);
            assert!(halted.report.message.contains("paths without documents"));
        };
        rig.mood(Mood::Refuses);
        rig.read(Reading::ShowMissing(tab, true));
        stands(&rig, Why::Refused);
        rig.mood(Mood::Answers);
        rig.ask(Reading::ShowMissing(tab, true));
        rig.ask(Reading::Stop(tab));
        stands(&rig, Why::Stopped);
        rig.set("safety.large_read_items", 5);
        rig.read(Reading::ShowMissing(tab, true));
        rig.no(tab);
        stands(&rig, Why::Declined);
        rig.set("safety.large_read_items", 1_000);
        rig.read(Reading::Again(tab));
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert!(collection.shows_missing() && collection.halted().is_none());
        assert!(rig.ids(tab).contains(&"ghost".to_owned()));
    }

    #[test]
    fn what_the_navigator_reads_is_no_tabs_and_what_was_stopped_is_counted() {
        covers!("FS-140");
        let mut rig = Rig::with_users(30);
        rig.put("teams/one", json!({}));
        let tab = rig.open("teams");
        let root = rig.root();
        let reads = |rig: &Rig| {
            let meter = &rig.front.firestore.meter;
            (
                meter.of_tab(&tab_name(tab), &root, true).exact.reads,
                meter.of_database(&root, true).exact.reads,
            )
        };
        assert_eq!(reads(&rig), (1, 1));
        rig.read(Reading::Toggle(root.at("users")));
        assert_eq!(reads(&rig), (1, 31));

        // The answer is there when the tab stops waiting for it: it was read and is billed.
        rig.ask(Reading::OpenInNewTab(root.at("users")));
        let second = rig.front.firestore_tab().unwrap().0;
        rig.spawner.run_until_stalled();
        rig.ask(Reading::Stop(second));
        rig.settle();
        assert_eq!(rig.why(second), Some(Why::Stopped));
        assert_eq!(reads(&rig), (1, 61));
    }

    #[test]
    fn a_typed_database_that_is_not_saved_says_so_until_it_is() {
        covers!("CON-104");
        let mut rig = Rig::new();
        rig.read(Reading::Browse(rig.connection.clone()));
        rig.put_in("archive-x", "daily/one");
        rig.kv.cut_after(0);
        let spot = Spot::database(&rig.connection, "archive-x");
        rig.read(Reading::OpenTyped(spot.clone()));
        let entries = rig.front.firestore.listed(&spot).unwrap().entries().len();
        assert_eq!(entries, 1);
        assert!(rig.front.firestore.unsaved(&spot).is_some());
        assert_eq!(rig.front.firestore.unsaved_in(&rig.connection), [&spot]);
        rig.kv.restore();
        rig.read(Reading::SaveTyped(spot.clone()));
        assert!(rig.front.firestore.unsaved(&spot).is_none());
        let databases = rig.front.firestore.databases(&rig.connection).unwrap();
        assert!(databases.get("archive-x").unwrap().added_by_hand);
    }

    #[test]
    fn documents_that_cannot_be_read_are_counted_over_the_pages() {
        covers!("FS-009");
        let mut rig = Rig::with_users(120);
        for at in [3, 70] {
            rig.put(&format!("users/u{at:04}"), json!({"x": {"laterValue": 1}}));
        }
        let users = rig.root().at("users");
        let tab = rig.open("users");
        rig.read(Reading::Toggle(users.clone()));
        rig.read(Reading::MoreInTab(tab));
        rig.read(Reading::More(users.clone(), None));
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!((collection.rows().len(), collection.unread()), (98, 2));
        let listed = rig.front.firestore.listed(&users).unwrap();
        assert_eq!((listed.entries().len(), listed.unread()), (98, 2));
        // A refresh counts them anew.
        rig.read(Reading::Refresh(tab));
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!((collection.rows().len(), collection.unread()), (98, 2));
    }

    #[test]
    fn a_page_of_large_documents_is_taken_in_a_slice_at_a_time() {
        covers!("FS-009");
        const SIZE: usize = 30_000;
        let mut rig = Rig::new();
        for at in 0..60 {
            let fields = json!({"text": {"stringValue": "x".repeat(SIZE)}});
            rig.put(&format!("large/l{at:02}"), fields);
        }
        rig.ask(Reading::Open(rig.root().at("large")));
        let tab = rig.front.firestore_tab().unwrap().0;
        let (mut rows, mut slices) = (0, 0);
        while rig.front.firestore.collection(tab).unwrap().is_loading() {
            // What waits is there without the engine doing anything more.
            if !rig.front.firestore.is_behind() {
                rig.spawner.run_until_stalled();
            }
            rig.front.follow();
            let there = rig.front.firestore.collection(tab).unwrap().rows().len();
            assert!((there - rows) * SIZE <= crate::tokens::data::TAKEN_BYTES + SIZE);
            slices += usize::from(there > rows);
            rows = there;
        }
        assert!((rows, slices >= 5) == (50, true), "{rows} in {slices}");
        assert!(!rig.front.firestore.is_behind());
    }

    #[test]
    fn what_a_refresh_took_the_place_of_is_let_go_a_slice_at_a_time() {
        covers!("FS-012");
        let mut rig = Rig::with_users(2_000);
        rig.set("behavior.firestore_page_size", 1_000);
        rig.set("safety.large_read_items", 1_000_000);
        let loads = |rig: &Rig, tab| rig.front.firestore.collection(tab).unwrap().is_loading();
        let tab = rig.open("users");
        for more in [true, false] {
            while loads(&rig, tab) {
                rig.settle();
            }
            if more {
                rig.ask(Reading::MoreInTab(tab));
            }
        }
        let rows = rig.front.firestore.collection(tab).unwrap().rows();
        let before: Vec<_> = rows.iter().map(Arc::downgrade).collect();
        let held = || before.iter().filter(|row| row.strong_count() > 0).count();
        assert_eq!(before.len(), 2_000);
        rig.ask(Reading::Refresh(tab));
        while loads(&rig, tab) {
            assert_eq!(held(), 2_000, "they are shown until it is whole");
            rig.spawner.run_until_stalled();
            rig.front.follow();
        }
        let mut slices = vec![held()];
        while rig.front.firestore.is_behind() {
            rig.front.follow();
            slices.push(held());
        }
        assert_eq!(slices, [2_000, 1_000, 0]);
        assert_eq!(rig.ids(tab).len(), 2_000);
    }

    #[test]
    fn parts_that_cannot_be_read_are_counted_over_the_pages() {
        covers!("FS-009");
        let mut rig = Rig::with_users(120);
        let tab = rig.open("users");
        let lost = |rig: &mut Rig, reading: Reading| {
            rig.ask(reading);
            let collection = rig.front.firestore.collection_mut(tab).unwrap();
            collection.take_part("not a part");
            rig.settle();
            rig.front.firestore.collection(tab).unwrap().unread()
        };
        assert_eq!(lost(&mut rig, Reading::Refresh(tab)), 1);
        assert_eq!(lost(&mut rig, Reading::MoreInTab(tab)), 2);
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.front.firestore.collection(tab).unwrap().unread(), 0);
    }

    #[test]
    fn nothing_of_a_document_that_is_gone_stays() {
        covers!("FS-027");
        let mut rig = Rig::with_users(1);
        let tab = rig.open("users/u0000");
        let document = rig.front.firestore.document_mut(tab).unwrap();
        document.json.form = JsonForm::Plain;
        document.json.prepared.text = String::from(SECRET);
        let documents = Arc::clone(&rig.network.documents);
        documents.lock().unwrap().remove("(default)", "users/u0000");
        rig.read(Reading::Refresh(tab));
        let document = rig.front.firestore.document(tab).unwrap();
        assert!(matches!(
            document.found(),
            Some(Found::Missing { gone: true, .. })
        ));
        assert_eq!(document.json.text(), "");
        assert_eq!(document.json.form, JsonForm::Plain);
    }

    #[test]
    fn the_meter_counts_the_tab_and_the_database_apart_from_real_reads() {
        covers!("FS-144");
        let mut rig = Rig::with_users(3);
        let first = rig.open("users");
        rig.read(Reading::OpenInNewTab(rig.root().at("users/u0001")));
        let second = rig.front.firestore_tab().unwrap().0;
        let root = rig.root();
        let reads = |rig: &Rig, tab: TabId| {
            let meter = &rig.front.firestore.meter;
            (
                meter.of_tab(&tab_name(tab), &root, true).exact.reads,
                meter.of_database(&root, true).exact.reads,
                meter.of_database(&root, false).exact.reads,
            )
        };
        assert_eq!(reads(&rig, first), (3, 4, 0));
        assert_eq!(reads(&rig, second), (1, 4, 0));
        rig.read(Reading::ResetMeter(rig.connection.clone()));
        assert_eq!(reads(&rig, first), (0, 0, 0));
    }

    #[test]
    fn a_typed_database_is_saved_once_it_answered_and_a_wrong_id_is_not_sent() {
        covers!("CON-104");
        use super::words::typed_problem;
        assert!(typed_problem("Not An ID").is_some() && typed_problem("(default)").is_none());
        let mut rig = Rig::new();
        rig.read(Reading::Browse(rig.connection.clone()));
        let known = |rig: &Rig, id: &str| {
            let databases = rig.front.firestore.databases(&rig.connection).unwrap();
            databases
                .get(id)
                .is_some_and(|database| database.added_by_hand)
        };
        rig.mood(Mood::NoDatabase);
        let wrong = Spot::database(&rig.connection, "wrong-one");
        rig.read(Reading::OpenTyped(wrong.clone()));
        let report = rig
            .front
            .firestore
            .listed(&wrong)
            .unwrap()
            .halted()
            .unwrap()
            .report
            .clone();
        assert!(report.next_step.contains("No database with this ID"));
        assert!(!known(&rig, "wrong-one"));
        rig.mood(Mood::Answers);
        rig.read(Reading::OpenTyped(Spot::database(
            &rig.connection,
            "archive",
        )));
        assert!(known(&rig, "archive"));
    }

    #[test]
    fn no_debug_form_shows_what_was_read_or_where() {
        covers!("SEC-091");
        let mut rig = Rig::new();
        let path = format!("{SECRET}/{SECRET}");
        rig.put(&path, json!({SECRET: {"stringValue": SECRET}}));
        rig.read(Reading::Toggle(rig.root()));
        let first = rig.open(SECRET);
        rig.read(Reading::OpenInNewTab(rig.root().at(&path)));
        assert_eq!(rig.ids(first), [SECRET]);
        let key = ColumnKey::Field(FieldPath::of(SECRET).unwrap());
        rig.read(Reading::Arrange(
            first,
            None,
            Arrange::Width(key.clone(), Some(90.0)),
        ));
        let action = Action::Firestore(Reading::Open(rig.root().at(&path)));
        let forms = [
            format!("{:?}", rig.front.firestore),
            format!("{:?}", rig.front.firestore.collection(first)),
            format!("{:?}", rig.front.firestore.listed(&rig.root())),
            format!("{:?}", rig.front.firestore.collection(first).unwrap().looks),
            format!("{action:?}"),
            format!(
                "{:?}",
                Reading::Arrange(first, None, Arrange::Hide(key, true))
            ),
        ];
        for form in forms {
            assert!(!form.contains(SECRET), "{form}");
        }
    }

    #[test]
    fn the_attributes_of_a_database_are_said_in_words() {
        covers!("FS-001");
        let mut database = DatabaseView::not_known("reports", true, false);
        assert_eq!(words::in_short(&database), None);
        for (_, value) in words::attributes(&database) {
            assert_eq!(value, "not known");
        }
        database.edition.value = Some(Shown::of("ENTERPRISE"));
        database.mode.read_as = Some("FIRESTORE_NATIVE");
        database.location = Some(Shown::of("eur3"));
        let said: Vec<String> = words::attributes(&database)
            .into_iter()
            .map(|(name, value)| format!("{name}: {value}"))
            .collect();
        assert_eq!(
            said,
            [
                "Edition: Enterprise",
                "Mode: not known, read as Native mode",
                "Firestore data access: not known",
                "Location: eur3",
                "Point-in-time recovery: not known",
            ]
        );
        assert_eq!(words::in_short(&database).unwrap(), "Enterprise · eur3");
    }
}
