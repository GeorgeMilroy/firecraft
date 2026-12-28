//! What the tree of a collection has loaded below its documents: the subcollections of a document,
//! and the documents of those, a page at a time and only when the user asks (UX-110, FS-005).
//!
//! It belongs to the documents it is below: it goes with them when they are read again. What comes
//! stays at its place, so that a node of the tree keeps its path: documents that a change made come
//! last, and those that were deleted stay, marked (FS-205).
//!
//! It is kept by path, not by node: in a collection group a document can stand among the rows and
//! below another of them, and what is below it is then shown at each of its nodes.

use std::collections::HashMap;
use std::sync::Arc;

use firecraft_engine::commands::firestore::{
    CollectionsOutput, CollectionsParams, DocumentsListOutput, DocumentsListParams,
    ListCollections, ListDocuments, ListedEntry,
};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::{DatabaseName, DocumentPath, Timestamp};

use super::super::changes::{Known, Missed, deleted, is_late};
use super::super::halted::Halted;
use super::super::rows;
use super::super::running::{LargeRead, Reader, Running};
use super::super::spot::{Spot, SpotKind};
use super::super::versions::Version;
use super::super::words::Sought;
use super::sheet::Sheet;
use crate::app::view::ErrorReport;
use crate::data_views::list::List;
use crate::data_views::rows::{DataRow, More};
use crate::data_views::tree_nodes::{Lazy, LoadedChildren, NodePath, Step, Tail};

/// What is listed at one place.
enum Listing {
    /// The IDs of a document's subcollections, in the order the server gave them.
    Groups(Vec<String>),
    Documents(Documents),
}

/// The documents of a collection, in the order they came.
#[derive(Default)]
struct Documents {
    rows: List<Arc<DataRow>>,
    /// Where each is, by its ID.
    places: HashMap<String, usize>,
    /// How many of them were deleted since.
    deleted: usize,
    /// How many arrived that cannot be read here (SEC-061).
    unread: u64,
    /// Their table, once a panel shows them, and what it was not told yet.
    sheet: Option<Box<Sheet>>,
    news: News,
}

/// What happened to documents since their table was told.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum News {
    #[default]
    None,
    /// More came after them.
    More,
    /// Some are others.
    Changed,
}

enum Asked {
    Groups(Running<CollectionsOutput>),
    /// With how many items were said to be loaded before.
    Documents(Running<DocumentsListOutput>, u64),
}

/// A change that was made while a page was on its way, which may hold the document as it was.
struct Patch {
    id: String,
    path: DocumentPath,
    now: Option<Version>,
    /// As that of a [`Change`](super::super::changes::Change).
    gone: Option<Timestamp>,
}

impl Patch {
    fn known(&self) -> Known {
        Known {
            written: self.now.as_ref().map(|now| now.updated),
            gone: self.gone,
        }
    }
}

/// What is known below one document or collection.
struct Branch {
    listing: Listing,
    /// A page was answered.
    read: bool,
    next: Option<String>,
    running: Option<Asked>,
    /// Why the last page did not come.
    failed: Option<String>,
    /// How many items were read here, or with these for the same request of the user's (PRD-015).
    items: u64,
    confirmed: Option<LargeRead>,
    asks: Option<LargeRead>,
    patches: Vec<Patch>,
}

/// What a page brought.
pub(super) struct Arrived {
    /// The place below which it came.
    pub path: String,
    /// How many items it counts as.
    pub items: u64,
    /// It was refused, or waits for an answer of the user's.
    pub halted: bool,
}

/// See the module documentation.
#[derive(Default)]
pub(super) struct Below {
    /// By the path of the document or the collection that they are below.
    branches: HashMap<String, Branch>,
    /// Those of which a page is on its way.
    awaited: Vec<String>,
    /// Those that wait for the answer to a large read.
    asking: Vec<String>,
    /// Those whose documents have a table.
    sheets: Vec<String>,
    /// By their paths.
    missed: Missed<String>,
}

impl Documents {
    /// Takes in a document of a page, unless a newer version of it is there, or it was found gone
    /// after that was written.
    fn take(&mut self, row: DataRow) {
        let Some(at) = self.places.get(&row.id).copied() else {
            self.push(row);
            return;
        };
        let newer = self
            .rows
            .get(at)
            .is_none_or(|held| rows::changed_at(&row) > rows::changed_at(held).max(held.gone));
        if newer {
            self.replace(at, row);
        }
    }

    fn replace(&mut self, at: usize, row: DataRow) {
        let was = self.rows.get(at).is_some_and(|row| row.is_deleted());
        let deleted = self.deleted.saturating_sub(usize::from(was));
        self.deleted = deleted.saturating_add(usize::from(row.is_deleted()));
        self.rows.replace(at, Arc::new(row));
        self.news = News::Changed;
    }

    fn push(&mut self, row: DataRow) {
        self.places.insert(row.id.clone(), self.rows.len());
        self.rows.push(Arc::new(row));
        if self.news == News::None {
            self.news = News::More;
        }
    }

    /// Tells their table what happened.
    fn tell(&mut self) {
        if let Some(sheet) = &mut self.sheet {
            let news = std::mem::take(&mut self.news);
            if news != News::None {
                sheet.follow(&self.rows, news == News::Changed);
            }
        }
    }

    fn find(&self, id: &str) -> Option<&Arc<DataRow>> {
        self.rows.get(*self.places.get(id)?)
    }

    /// Whether `id` stands before the last that was read, so that no later page brings it.
    fn is_passed(&self, id: &str) -> bool {
        let last = self.rows.iter().map(|row| row.id.as_bytes()).max();
        last.is_some_and(|last| id.as_bytes() < last)
    }
}

impl Branch {
    fn new(spot: &Spot) -> Self {
        Self {
            listing: if spot.kind() == SpotKind::Collection {
                Listing::Documents(Documents::default())
            } else {
                Listing::Groups(Vec::new())
            },
            read: false,
            next: None,
            running: None,
            failed: None,
            items: 0,
            confirmed: None,
            asks: None,
            patches: Vec::new(),
        }
    }

    const fn len(&self) -> usize {
        match &self.listing {
            Listing::Groups(names) => names.len(),
            Listing::Documents(documents) => documents.rows.len(),
        }
    }

    /// Whether all there is was read.
    const fn is_whole(&self) -> bool {
        self.read && self.next.is_none()
    }

    /// Asks for the first page, or the next. `beside` is how many items were read for the same
    /// request of the user's, those of this place among them, and `confirmed` what they agreed to
    /// for all of these.
    fn send(
        &mut self,
        engine: &Reader,
        spot: &Spot,
        beside: u64,
        confirmed: Option<LargeRead>,
    ) -> bool {
        if self.running.is_some() || self.is_whole() {
            return false;
        }
        self.failed = None;
        self.asks = None;
        let engine = engine.below(spot);
        let connection = spot.connection.clone();
        let database = Some(spot.database.clone());
        let page_token = self.next.clone();
        let path = spot.path().map(str::to_owned);
        self.running = Some(match &self.listing {
            Listing::Groups(_) => {
                Asked::Groups(engine.call::<ListCollections>(CollectionsParams {
                    connection,
                    database,
                    parent: path,
                    page_token,
                }))
            }
            Listing::Documents(_) => {
                let loaded = self.items.max(beside);
                let params = DocumentsListParams {
                    connection,
                    database,
                    collection: path.unwrap_or_default(),
                    page_size: engine.page_size(),
                    page_token,
                    show_missing: false,
                    loaded,
                };
                let confirmed = confirmed.or(self.confirmed);
                let running = engine.call_confirming::<ListDocuments>(params, confirmed);
                Asked::Documents(running, loaded)
            }
        });
        true
    }

    /// Takes in what was answered; none while nothing was. How many items it counts as.
    fn follow(&mut self, spot: &str, this: &DatabaseName) -> Option<Result<u64, Error>> {
        let mut before = 0;
        let result = match self.running.as_mut()? {
            Asked::Groups(running) => running.ended()?.map(|output| {
                self.take_groups(spot, &output);
                0
            }),
            Asked::Documents(running, loaded) => {
                before = *loaded;
                running.ended()?.map(|output| {
                    let items = output.loaded.saturating_sub(before);
                    self.take_documents(spot, this, output);
                    self.items = self.items.saturating_add(items);
                    items
                })
            }
        };
        self.running = None;
        if let Err(error) = &result {
            self.fail(error, before);
        } else {
            self.read = true;
        }
        for patch in std::mem::take(&mut self.patches) {
            self.patch(&patch);
        }
        Some(result)
    }

    fn take_groups(&mut self, spot: &str, output: &CollectionsOutput) {
        let Listing::Groups(names) = &mut self.listing else {
            return;
        };
        for path in &output.collections {
            let name = below(spot, path);
            if let Some(name) = name.filter(|name| !names.iter().any(|known| known == name)) {
                names.push(name.to_owned());
            }
        }
        self.next.clone_from(&output.next_page_token);
    }

    fn take_documents(&mut self, spot: &str, this: &DatabaseName, output: DocumentsListOutput) {
        let Listing::Documents(documents) = &mut self.listing else {
            return;
        };
        let mut lost = output.unread;
        for entry in &output.entries {
            let of_this = |entry: &&ListedEntry| matches!(entry, ListedEntry::Found(_));
            let row = Some(entry).filter(of_this);
            let row = row.and_then(|entry| rows::listed(entry, this));
            // One from another place is none of these, whatever the answer says.
            let row = row.filter(|(row, _)| {
                rows::path_of(row)
                    .and_then(|path| below(spot, path))
                    .is_some()
            });
            match row {
                Some((row, _)) => documents.take(row),
                None => lost = lost.saturating_add(1),
            }
        }
        documents.unread = documents.unread.saturating_add(lost);
        self.next = output.next_page_token;
    }

    fn fail(&mut self, error: &Error, loaded: u64) {
        self.asks = LargeRead::of(error, loaded, 0);
        if self.asks.is_none() {
            let halted = Halted::refused(error, "", Sought::Listing);
            self.failed = Some(said(&halted.report));
        }
    }

    /// The document `id` is `now`, or was not there at `gone`. Whether anything changed. `missed` is
    /// what is known of it while it is not shown.
    fn landed(
        &mut self,
        id: &str,
        path: &DocumentPath,
        (now, gone): (Option<&Version>, Option<Timestamp>),
        missed: Known,
    ) -> bool {
        let Listing::Documents(documents) = &self.listing else {
            return false;
        };
        let held = documents.find(id).map(|row| &**row);
        let known = held.map_or(missed, |held| Known::of(Some(held)));
        let patches = self.patches.iter().filter(|patch| patch.id == id);
        let known = patches.fold(known, |known, patch| known.and(patch.known()));
        if is_late(known, now, gone) {
            return false;
        }
        if self.running.is_some() {
            self.patches.push(Patch {
                id: id.to_owned(),
                path: path.clone(),
                now: now.cloned(),
                gone,
            });
        }
        self.read && self.put(id, path, now, gone)
    }

    fn put(
        &mut self,
        id: &str,
        path: &DocumentPath,
        now: Option<&Version>,
        gone: Option<Timestamp>,
    ) -> bool {
        let Listing::Documents(documents) = &mut self.listing else {
            return false;
        };
        let at = documents.places.get(id).copied();
        match (at, now) {
            (Some(at), Some(now)) => {
                documents.replace(at, now.row(path, false, None, None));
                true
            }
            (Some(at), None) => {
                let Some(row) = documents.rows.get(at) else {
                    return false;
                };
                let row = deleted(row, gone);
                documents.replace(at, row);
                true
            }
            // It may come with the next page.
            (None, Some(now)) if self.next.is_none() || documents.is_passed(id) => {
                documents.push(now.row(path, false, None, None));
                true
            }
            (None, _) => false,
        }
    }

    /// Makes good what a page that was asked for before a change brought: the document as it was.
    fn patch(&mut self, patch: &Patch) {
        let Listing::Documents(documents) = &self.listing else {
            return;
        };
        let held = documents
            .find(&patch.id)
            .and_then(|row| rows::changed_at(row));
        let old = match (&patch.now, held) {
            (Some(now), Some(held)) => held < now.updated,
            // Deleted: what was written since is another document.
            (None, Some(held)) => patch.gone.is_some_and(|gone| held <= gone),
            // It was read before it was created.
            (Some(_), None) => true,
            (None, None) => false,
        };
        if old && self.read {
            self.put(&patch.id, &patch.path, patch.now.as_ref(), patch.gone);
        }
    }

    /// What stands after what is listed.
    fn ending(&self) -> Option<Tail> {
        match &self.failed {
            _ if self.running.is_some() || self.asks.is_some() => Some(Tail::Loading),
            Some(why) => Some(Tail::Failed(why.clone())),
            None => self.next.is_some().then_some(Tail::More),
        }
    }

    /// How many documents arrived here that cannot be read (SEC-061).
    const fn unread(&self) -> u64 {
        match &self.listing {
            Listing::Documents(documents) => documents.unread,
            Listing::Groups(_) => 0,
        }
    }

    /// What the tree shows of it at `node`.
    fn show(&self, node: &NodePath, into: &mut LoadedChildren) {
        let ending = self.ending();
        if !self.read {
            match ending {
                Some(Tail::Loading) => into.set(node.clone(), Lazy::Loading),
                Some(Tail::Failed(why)) => into.set(node.clone(), Lazy::Failed(why)),
                Some(Tail::More) | None => {}
            }
            return;
        }
        let lazy = match &self.listing {
            Listing::Groups(names) => Lazy::Groups(names.clone()),
            Listing::Documents(documents) => Lazy::Rows {
                rows: documents.rows.clone(),
                more: More::None,
                deleted: documents.deleted,
                unread: documents.unread,
            },
        };
        into.set(node.clone(), lazy);
        if let Some(ending) = ending {
            into.set_tail(node.clone(), ending);
        }
    }
}

/// The ID of `path`, when it is directly below `above`.
fn below<'a>(above: &str, path: &'a str) -> Option<&'a str> {
    let id = path.strip_prefix(above)?.strip_prefix('/')?;
    (!id.is_empty() && !id.contains('/')).then_some(id)
}

/// The documents that `path` goes through, itself among them when it is one.
fn documents_of(path: &str) -> impl Iterator<Item = &str> {
    let ends = path.match_indices('/').map(|(at, _)| at);
    let ends = ends.chain(std::iter::once(path.len()));
    // A collection's part and a document's follow each other, a collection's first.
    let ends = ends.scan(true, |is_document, end| {
        *is_document = !*is_document;
        Some((*is_document, end))
    });
    let ends = ends.filter_map(|(is_document, end)| is_document.then_some(end));
    ends.filter_map(|end| path.get(..end))
}

/// Where the documents that a branch goes through stand among the rows of the collection.
pub(super) type Tops<'a> = HashMap<&'a str, Vec<usize>>;

/// The documents that `paths` go through, none of which has a place yet.
pub(super) fn tops_of<'a>(paths: impl Iterator<Item = &'a str>) -> Tops<'a> {
    let documents = paths.flat_map(documents_of);
    documents.map(|path| (path, Vec::new())).collect()
}

/// Why something was not loaded, in one line.
pub(super) fn said(report: &ErrorReport) -> String {
    let why = report.next_step.trim_end_matches('.');
    if why.is_empty() {
        tr!("the request was refused")
    } else {
        why.to_owned()
    }
}

impl Below {
    /// Asks for what comes next below `spot`: the first page, the page after what is there, or the
    /// one that did not come. Whether a request went out.
    pub(super) fn load(
        &mut self,
        engine: &Reader,
        spot: &Spot,
        beside: u64,
        confirmed: Option<LargeRead>,
    ) -> bool {
        let Some(path) = spot.path() else {
            return false;
        };
        let branch = self.branches.entry(path.to_owned());
        let branch = branch.or_insert_with(|| Branch::new(spot));
        let sent = branch.send(engine, spot, beside, confirmed);
        if sent {
            self.asking.retain(|it| it != path);
            self.awaited.push(path.to_owned());
        }
        sent
    }

    /// Whether a page is on its way below `path`.
    pub(super) fn is_loading(&self, path: &str) -> bool {
        self.awaited.iter().any(|it| it == path)
    }

    /// Whether everything directly below `path` was loaded.
    pub(super) fn is_whole(&self, path: &str) -> bool {
        self.branches.get(path).is_some_and(Branch::is_whole)
    }

    /// Whether a page was answered below `path`, what stands after what is listed there, and how
    /// many documents of it cannot be read.
    pub(super) fn standing(&self, path: &str) -> (bool, Option<Tail>, u64) {
        let branch = self.branches.get(path);
        branch.map_or((false, None, 0), |branch| {
            (branch.read, branch.ending(), branch.unread())
        })
    }

    /// Whether what would be read below `path` waits for the answer to a question.
    pub(super) fn waits(&self, path: &str) -> bool {
        let branch = self.branches.get(path);
        branch.is_some_and(|branch| branch.asks.is_some())
    }

    /// How many are listed directly below `path`.
    pub(super) fn len(&self, path: &str) -> usize {
        self.branches.get(path).map_or(0, Branch::len)
    }

    /// The IDs of the collections below the document at `path`, from the one at `from` on.
    pub(super) fn groups(&self, path: &str, from: usize) -> &[String] {
        match self.branches.get(path).map(|branch| &branch.listing) {
            Some(Listing::Groups(names)) => names.get(from..).unwrap_or_default(),
            _ => &[],
        }
    }

    /// The documents of the collection at `path`, from the one at `from` on, each with its place.
    pub(super) fn documents(
        &self,
        path: &str,
        from: usize,
    ) -> impl Iterator<Item = (usize, &Arc<DataRow>)> {
        let rows = match self.branches.get(path).map(|branch| &branch.listing) {
            Some(Listing::Documents(documents)) => Some(documents.rows.iter_from(from)),
            _ => None,
        };
        (from..).zip(rows.into_iter().flatten())
    }

    /// The document at `path`, when it was loaded here.
    pub(super) fn found(&self, path: &str) -> Option<&Arc<DataRow>> {
        let (above, id) = path.rsplit_once('/')?;
        match &self.branches.get(above)?.listing {
            Listing::Documents(documents) => documents.find(id),
            Listing::Groups(_) => None,
        }
    }

    /// The place of the document `id` among those of the collection at `above`.
    pub(super) fn row_of(&self, above: &str, id: &str) -> Option<usize> {
        match &self.branches.get(above)?.listing {
            Listing::Documents(documents) => documents.places.get(id).copied(),
            Listing::Groups(_) => None,
        }
    }

    /// The node that the document or the collection at `path` is in the tree of `place`, which
    /// begins with the documents of that collection, or with that document.
    pub(super) fn node_in(&self, place: &Spot, path: &str) -> Option<NodePath> {
        let above = place.path()?;
        let mut is_document = place.kind() == SpotKind::Document;
        let mut steps = Vec::from_iter(is_document.then_some(Step::Row(0)));
        let rest = path.strip_prefix(above)?;
        if rest.is_empty() {
            return is_document.then_some(NodePath(steps));
        }
        let mut here = above.to_owned();
        for id in rest.strip_prefix('/')?.split('/') {
            is_document = !is_document;
            steps.push(if is_document {
                Step::Row(self.row_of(&here, id)?)
            } else {
                Step::Group(id.to_owned())
            });
            here.push('/');
            here.push_str(id);
        }
        Some(NodePath(steps))
    }

    /// The nodes of the tree that the document or the collection at `path` is, those nearest to
    /// the top first. `tops` has the documents that it goes through.
    pub(super) fn nodes_of(&self, path: &str, tops: &Tops<'_>) -> Vec<NodePath> {
        let mut nodes: Vec<NodePath> = Vec::new();
        let mut here = String::with_capacity(path.len());
        let mut is_document = true;
        for id in path.split('/') {
            is_document = !is_document;
            let step = if !is_document {
                Some(Step::Group(id.to_owned()))
            } else {
                match self.branches.get(&here).map(|branch| &branch.listing) {
                    Some(Listing::Documents(documents)) => {
                        documents.places.get(id).copied().map(Step::Row)
                    }
                    _ => None,
                }
            };
            if !here.is_empty() {
                here.push('/');
            }
            here.push_str(id);
            let below = step.into_iter().flat_map(|step| {
                let nodes = nodes.iter();
                nodes.map(move |node| node.with(step.clone()))
            });
            let below: Vec<NodePath> = below.collect();
            let top = tops.get(here.as_str()).filter(|_| is_document);
            nodes = top
                .into_iter()
                .flatten()
                .copied()
                .map(NodePath::row)
                .collect();
            nodes.extend(below);
        }
        nodes
    }

    /// The paths below which something was asked for.
    pub(super) fn paths(&self) -> impl Iterator<Item = &str> {
        self.branches.keys().map(String::as_str)
    }

    /// Whether the document at `path` is loaded, or would be shown if it was there.
    pub(super) fn knows(&self, path: &str) -> bool {
        let above = path.rsplit_once('/').map(|(above, _)| above);
        let branch = above.and_then(|above| self.branches.get(above));
        branch.is_some_and(|branch| branch.read)
    }

    /// Takes in every page that has come.
    pub(super) fn follow(&mut self, this: &DatabaseName) -> Vec<Arrived> {
        let mut arrived = Vec::new();
        for path in std::mem::take(&mut self.awaited) {
            let Some(branch) = self.branches.get_mut(&path) else {
                continue;
            };
            let Some(result) = branch.follow(&path, this) else {
                self.awaited.push(path);
                continue;
            };
            if branch.asks.is_some() {
                self.asking.push(path.clone());
            }
            arrived.push(Arrived {
                halted: result.is_err(),
                items: result.unwrap_or_default(),
                path,
            });
        }
        arrived
    }

    /// The document at `spot` is `now`, or is not there any more. Whether anything changed here.
    pub(super) fn landed(
        &mut self,
        spot: &Spot,
        path: &DocumentPath,
        now: Option<&Version>,
        was: Option<Timestamp>,
    ) -> bool {
        let Some((above, id)) = spot.path().and_then(|path| path.rsplit_once('/')) else {
            return false;
        };
        let name = spot.path().unwrap_or_default();
        let missed = self.missed.known(name);
        let mut changed = false;
        if let Some(branch) = self.branches.get_mut(above) {
            changed |= branch.landed(id, path, (now, was), missed);
        }
        let document = above.rsplit_once('/').map(|(document, _)| document);
        let mut near = document.into_iter().chain([above]);
        if now.is_none() && near.any(|path| self.branches.contains_key(path)) {
            self.missed.note(name.to_owned(), was);
        }
        // A collection is there as soon as it holds a document. Whether it is gone with one is not
        // known.
        if now.is_some()
            && !is_late(missed, now, was)
            && let Some((document, group)) = above.rsplit_once('/')
            && let Some(branch) = self.branches.get_mut(document)
            && branch.is_whole()
            && let Listing::Groups(names) = &mut branch.listing
            && !names.iter().any(|name| name == group)
        {
            names.push(group.to_owned());
            changed = true;
        }
        changed
    }

    /// Shows the document at `path` as `row`, which is loaded here too.
    pub(super) fn replace(&mut self, path: &str, row: DataRow) {
        let Some((above, _)) = path.rsplit_once('/') else {
            return;
        };
        if let Some(branch) = self.branches.get_mut(above)
            && let Listing::Documents(documents) = &mut branch.listing
            && let Some(at) = documents.places.get(&row.id).copied()
        {
            documents.replace(at, row);
        }
    }

    /// Whether a page that is on its way can bring the document at `path` as it was before now.
    pub(super) fn awaits(&self, path: &str) -> bool {
        let above = path.rsplit_once('/').map(|(above, _)| above);
        above.is_some_and(|above| self.is_loading(above))
    }

    /// The paths of what no node of the tree shows any more, now that the rows are `tops`.
    pub(super) fn homeless(&self, tops: &Tops<'_>) -> Vec<String> {
        let paths = self.branches.keys();
        let homeless = paths.filter(|path| self.nodes_of(path, tops).is_empty());
        homeless.cloned().collect()
    }

    /// Lets go of what is below `paths`, and of what is on its way for it.
    pub(super) fn forget(&mut self, paths: &[String]) {
        for path in paths {
            self.branches.remove(path);
        }
        let branches = &self.branches;
        self.awaited.retain(|path| branches.contains_key(path));
        self.asking.retain(|path| branches.contains_key(path));
        self.sheets.retain(|path| branches.contains_key(path));
    }

    /// Has a table for the documents of the collection at `path`, `new` where there is none.
    /// Whether that is so.
    pub(super) fn open_sheet(&mut self, path: &str, new: impl FnOnce() -> Sheet) -> bool {
        let Some(Listing::Documents(documents)) = self
            .branches
            .get_mut(path)
            .map(|branch| &mut branch.listing)
        else {
            return false;
        };
        if documents.sheet.is_some() {
            return false;
        }
        documents.sheet = Some(Box::new(new()));
        documents.news = News::Changed;
        documents.tell();
        self.sheets.push(path.to_owned());
        true
    }

    /// Tells the tables what happened to their documents.
    pub(super) fn tell_sheets(&mut self) {
        for path in &self.sheets {
            if let Some(Listing::Documents(documents)) = self
                .branches
                .get_mut(path)
                .map(|branch| &mut branch.listing)
            {
                documents.tell();
            }
        }
    }

    /// Does `with` to every table.
    pub(super) fn each_sheet(&mut self, mut with: impl FnMut(&mut Sheet)) {
        for path in &self.sheets {
            if let Some(Listing::Documents(documents)) = self
                .branches
                .get_mut(path)
                .map(|branch| &mut branch.listing)
                && let Some(sheet) = &mut documents.sheet
            {
                with(sheet);
            }
        }
    }

    /// Counts what changed of the tables.
    pub(super) fn sheet_state(&self) -> u64 {
        let sheets = self.sheets.iter().filter_map(|path| self.sheet(path));
        sheets.fold(0, |state, sheet| state.wrapping_add(sheet.state()))
    }

    pub(super) fn sheet(&self, path: &str) -> Option<&Sheet> {
        match &self.branches.get(path)?.listing {
            Listing::Documents(documents) => documents.sheet.as_deref(),
            Listing::Groups(_) => None,
        }
    }

    pub(super) fn sheet_mut(&mut self, path: &str) -> Option<&mut Sheet> {
        match &mut self.branches.get_mut(path)?.listing {
            Listing::Documents(documents) => documents.sheet.as_deref_mut(),
            Listing::Groups(_) => None,
        }
    }

    /// The large read that waits for an answer, and the place it would read.
    pub(super) fn asks(&self) -> Option<(&str, LargeRead)> {
        let path = self.asking.first()?;
        Some((path, self.branches.get(path)?.asks?))
    }

    /// Answers it. What was agreed to, when it is to go on.
    pub(super) fn answer(&mut self, go_on: bool) -> Option<LargeRead> {
        let path = self.asking.first()?.clone();
        self.asking.remove(0);
        let branch = self.branches.get_mut(&path)?;
        let asks = branch.asks.take()?;
        if go_on {
            branch.confirmed = Some(asks);
            return Some(asks);
        }
        branch.failed = Some(tr!("you chose not to read that much"));
        None
    }

    /// Stops the page that is on its way below `path`; what was read stays.
    pub(super) fn stop(&mut self, path: &str) {
        self.awaited.retain(|it| it != path);
        self.asking.retain(|it| it != path);
        if let Some(branch) = self.branches.get_mut(path) {
            branch.running = None;
            branch.asks = None;
            // They make good what that page would have brought. The one that is asked for next is
            // read after them.
            branch.patches.clear();
        }
    }

    /// Stops every page that is on its way, and takes back the questions before those that wait for
    /// an answer. Whether there was one.
    pub(super) fn stop_all(&mut self) -> bool {
        let due: Vec<_> = self.awaited.iter().chain(&self.asking).cloned().collect();
        for path in &due {
            self.stop(path);
        }
        !due.is_empty()
    }

    /// Whether any page is on its way.
    pub(super) const fn is_busy(&self) -> bool {
        !self.awaited.is_empty()
    }

    /// How many documents arrived that cannot be read here (SEC-061).
    pub(super) fn unread(&self) -> u64 {
        let unread = self.branches.values().map(Branch::unread);
        unread.fold(0, u64::saturating_add)
    }

    /// The same of what is below the documents of the collection, or the document, at `place`.
    pub(super) fn unread_in(&self, place: &Spot) -> u64 {
        let below = self.branches.iter().filter(|(path, _)| {
            let rest = place.path().and_then(|above| path.strip_prefix(above));
            rest.is_some_and(|rest| rest.starts_with('/'))
        });
        let unread = below.map(|(_, branch)| branch.unread());
        unread.fold(0, u64::saturating_add)
    }

    /// What is loaded as the tree of `place` takes it.
    pub(super) fn shown_in(&self, place: &Spot) -> LoadedChildren {
        let mut children = LoadedChildren::default();
        for (path, branch) in &self.branches {
            if let Some(node) = self.node_in(place, path) {
                branch.show(&node, &mut children);
            }
        }
        children
    }

    /// The same as the tree takes it: at every node that it is below.
    pub(super) fn shown(&self, tops: &Tops<'_>) -> LoadedChildren {
        let mut children = LoadedChildren::default();
        for (path, branch) in &self.branches {
            for node in self.nodes_of(path, tops) {
                branch.show(&node, &mut children);
            }
        }
        children
    }
}

#[cfg(test)]
mod a_document_that_a_later_page_brings_again {
    use firecraft_model::firestore::{Map, Timestamp, Value};
    use firecraft_testkit::covers;

    use super::Documents;
    use crate::data_views::rows::{DataRow, Mark, MetaValue};

    fn ada(n: i64, changed: i64) -> DataRow {
        let mut fields = Map::default();
        fields.insert(String::from("n"), Value::Integer(n));
        let time = Timestamp::new(changed, 0).unwrap();
        DataRow {
            id: "ada".into(),
            fields,
            metadata: vec![None, Some(MetaValue::Value(Value::Timestamp(time)))],
            mark: None,
            gone: None,
        }
    }

    fn held(documents: &Documents) -> (usize, i64, bool, usize) {
        let row = documents.find("ada").unwrap();
        let Some(Value::Integer(n)) = row.fields.get("n") else {
            panic!("no number");
        };
        (
            documents.rows.len(),
            *n,
            row.is_deleted(),
            documents.deleted,
        )
    }

    #[test]
    fn stands_once_as_it_was_last_changed() {
        covers!("FS-005");
        let mut documents = Documents::default();
        documents.take(ada(1, 10));
        documents.take(ada(2, 20));
        assert_eq!(held(&documents), (1, 2, false, 0));
        // An older one does not undo what the user has seen or changed.
        documents.take(ada(1, 10));
        assert_eq!(held(&documents), (1, 2, false, 0));
        let gone = DataRow {
            mark: Some(Mark::Deleted),
            // What is of before is gone, whichever version it is.
            gone: Timestamp::new(25, 0),
            ..ada(2, 20)
        };
        documents.replace(0, gone);
        documents.take(ada(2, 20));
        documents.take(ada(3, 25));
        assert_eq!(held(&documents), (1, 2, true, 1));
        // One that was written later is there.
        documents.take(ada(3, 30));
        assert_eq!(held(&documents), (1, 3, false, 0));
        documents.replace(0, ada(4, 40));
        assert_eq!(held(&documents), (1, 4, false, 0));
    }
}
