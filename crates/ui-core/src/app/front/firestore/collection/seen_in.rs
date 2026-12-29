//! What a panel shows as a tree and as JSON (UX-214). Both are of what the panel lists: the
//! documents of a collection, one document, or what is in a map or an array of it.
//!
//! A tree is known by its place: the collection or the document that it is of. The nodes of a
//! collection begin at the places of its documents, and those of a document at the first row, so
//! that a node means the same whatever happens in the panels before it. The first panel has the
//! open nodes of the tree of the tab, as its table has the order and the selection of that of the
//! tab.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use firecraft_model::firestore::DatabaseName;

use super::super::spot::{Spot, SpotKind};
use super::loaded::Rows;
use super::panels::{Item, Panel, PanelOf, PanelView};
use super::sheet::TableView;
use super::{Collection, Sighting};
use crate::data_views::find::matches;
use crate::data_views::json_state::{JsonSource, JsonViewState};
use crate::data_views::list::List;
use crate::data_views::listed_json::ListedJson;
use crate::data_views::rows::DataRow;
use crate::data_views::tree_nodes::{LoadedChildren, NodePath, Step};

/// What the tree of a panel is made of.
pub struct PanelTree {
    /// The place that its nodes are of.
    pub place: Spot,
    /// Only what is below this node is shown; none shows the documents themselves.
    pub root: Option<NodePath>,
    pub rows: Rows,
    pub missing: List<usize>,
    /// The documents that are let through, as they rise; none while nothing is filtered.
    pub passes: Option<List<usize>>,
    pub open: HashSet<NodePath>,
    pub children: LoadedChildren,
    /// While it is the same, rows were only added after those there were; none for one document.
    pub since: Option<((u64, u64), String)>,
}

/// What the text of a panel was written of.
#[derive(Clone)]
enum Source {
    Rows {
        base: (u64, u64),
        named: String,
        count: usize,
    },
    Document(Arc<DataRow>),
}

/// The text of a panel.
#[derive(Clone)]
pub struct PanelText {
    of: (Spot, Vec<Item>),
    /// Its form, its folds and its lines.
    pub view: JsonViewState,
    source: Option<Source>,
    /// The documents it is of, by their lines; none for one document or a value.
    written: Option<ListedJson>,
}

impl PanelText {
    fn new(of: (Spot, Vec<Item>)) -> Self {
        Self {
            of,
            view: JsonViewState::default(),
            source: None,
            written: None,
        }
    }

    /// The documents whose text it is, by the lines they are on.
    #[must_use]
    pub const fn documents(&self) -> Option<&ListedJson> {
        self.written.as_ref()
    }

    /// The same when it is large, so that it is written as it is read.
    #[must_use]
    pub fn listed(&self) -> Option<&ListedJson> {
        self.documents().filter(|_| self.view.is_large())
    }

    /// The whole text.
    #[must_use]
    pub fn text(&self) -> String {
        let listed = self.listed().map(ListedJson::text);
        listed.unwrap_or_else(|| self.view.text().to_owned())
    }

    fn is_written(&self) -> bool {
        self.view.prepared.key.map(|(_, form)| form) == Some(self.view.form)
    }

    /// Writes the fields of `row`, or the value of it that `of` is.
    fn write_one(&mut self, of: &PanelOf, row: &Arc<DataRow>, this: &DatabaseName, state: u64) {
        let same = matches!(&self.source, Some(Source::Document(it)) if Arc::ptr_eq(it, row));
        if same && self.is_written() {
            return;
        }
        let source = match of.value() {
            Some(value) => JsonSource::Value(value),
            None => JsonSource::Fields(&row.fields),
        };
        self.view.prepare_source(source, state, this);
        self.source = Some(Source::Document(Arc::clone(row)));
        self.written = None;
    }
}

/// What the panels of a tab have of trees and texts.
#[derive(Default)]
pub(super) struct Sights {
    /// The open nodes of each tree but that of the tab, by the path of its place.
    open: HashMap<String, HashSet<NodePath>>,
    /// Of the panels that show JSON, by their levels.
    texts: Vec<Option<PanelText>>,
    /// Counts the texts, so that no two are taken for the same.
    written: u64,
}

impl Sights {
    /// The rows are others: nothing of the old ones stays.
    pub(super) fn clear(&mut self) {
        self.open.clear();
        self.texts.clear();
    }

    /// Lets go of the open nodes of what `gone` led to, or was in.
    pub(super) fn forget(&mut self, gone: &[String]) {
        self.open
            .retain(|path, _| !gone.iter().any(|gone| is_near(path, gone)));
    }
}

/// Whether one of these paths is the other, or leads to it.
pub(super) fn is_near(one: &str, other: &str) -> bool {
    let leads = |to: &str, from: &str| {
        let rest = to.strip_prefix(from);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    leads(one, other) || leads(other, one)
}

impl PanelOf {
    /// What it is of, whatever was read of it since; none for what is not there.
    #[must_use]
    pub fn place(&self) -> Option<(Spot, Vec<Item>)> {
        match self {
            Self::Documents(spot) | Self::Document { spot, .. } => Some((spot.clone(), Vec::new())),
            Self::Value { spot, steps, .. } => Some((spot.clone(), steps.clone())),
            Self::Absent => None,
        }
    }
}

/// While it is the same, rows were only added to `table`.
const fn state_of(table: TableView<'_>) -> (u64, u64) {
    let (loads, base, _) = table.since();
    (loads, base)
}

fn step_of(item: &Item) -> Step {
    match item {
        Item::Index(at) => Step::Index(*at),
        Item::Document(name) | Item::Collection(name) | Item::Field(name) => {
            Step::Field(name.clone())
        }
    }
}

impl Collection {
    /// `place` where it is another than that of the tab, whose tree is meant without one.
    fn deeper<'a>(&self, place: Option<&'a Spot>) -> Option<&'a Spot> {
        place.filter(|place| **place != self.spot)
    }

    /// The document at `spot`, as the tab has it, and whether there is one at its path.
    pub(super) fn document_here(&self, spot: &Spot) -> Option<(&Arc<DataRow>, bool)> {
        if let Some(row) = self.below.found(self.path_here(spot)?) {
            return Some((row, !row.is_deleted()));
        }
        let at = self.seen_at(spot, &mut Sighting::default())?;
        Some((self.shown.rows.get(at)?, !self.missing().contains(&at)))
    }

    /// Whether the documents of the collection at `spot` are among what is loaded, here or below.
    #[must_use]
    pub fn has_documents_of(&self, spot: &Spot) -> bool {
        let below = |path| spot.kind() == SpotKind::Collection && self.below.standing(path).0;
        *spot == self.spot || self.path_here(spot).is_some_and(below)
    }

    /// The nodes that are open in the tree of `place`, or of the tab.
    #[must_use]
    pub fn open_in(&self, place: Option<&Spot>) -> Option<&HashSet<NodePath>> {
        match self.deeper(place) {
            None => Some(&self.looks.open),
            Some(place) => self.sights.open.get(self.path_here(place)?),
        }
    }

    /// The same, to be changed; none for a place of another database.
    pub fn open_in_mut(&mut self, place: Option<&Spot>) -> Option<&mut HashSet<NodePath>> {
        match self.deeper(place) {
            None => Some(&mut self.looks.open),
            Some(place) => {
                let path = self.path_here(place)?.to_owned();
                Some(self.sights.open.entry(path).or_default())
            }
        }
    }

    /// The nodes that the document at `spot` is in the tree of `place`, as [`Self::nodes_of`].
    pub fn nodes_in(
        &self,
        place: Option<&Spot>,
        spot: &Spot,
        seen: &mut Sighting,
    ) -> Vec<NodePath> {
        let Some(place) = self.deeper(place) else {
            return self.nodes_of(spot, seen);
        };
        let path = self.path_here(spot);
        Vec::from_iter(path.and_then(|path| self.below.node_in(place, path)))
    }

    /// Where the document at `spot` is shown in the table of `place`, as [`Self::place_of`].
    pub fn place_in(&self, place: &Spot, spot: &Spot, seen: &mut Sighting) -> Option<usize> {
        let row = if *place == self.spot {
            self.seen_at(spot, seen)?
        } else {
            let (above, id) = self.path_here(spot)?.rsplit_once('/')?;
            let is_there = self.path_here(place) == Some(above);
            self.below.row_of(above, id).filter(|_| is_there)?
        };
        self.table_of(place)?.order().place_of(row)
    }

    /// What the tree of `panel` is made of; none where it is not among what is loaded.
    #[must_use]
    pub fn panel_tree(&self, panel: &Panel) -> Option<PanelTree> {
        let (place, steps) = panel.of.place()?;
        let open = self.open_in(Some(&place)).cloned().unwrap_or_default();
        let children = match self.deeper(Some(&place)) {
            None => self.children(),
            Some(place) => self.below.shown_in(place),
        };
        match &panel.of {
            PanelOf::Documents(_) => {
                let table = self.table_of(&place)?;
                let rows = table.rows();
                Some(PanelTree {
                    root: None,
                    rows: rows.clone(),
                    missing: table.missing().clone(),
                    passes: self.let_through(&place, rows, &panel.filter),
                    open,
                    children,
                    since: Some((state_of(table), panel.filter.clone())),
                    place,
                })
            }
            PanelOf::Document { row, .. } | PanelOf::Value { row, .. } => {
                let there = !matches!(panel.of, PanelOf::Document { there: false, .. });
                let top = NodePath::row(0);
                let root = steps.iter().map(step_of);
                Some(PanelTree {
                    root: Some(root.fold(top, |node, step| node.with(step))),
                    rows: [Arc::clone(row)].into_iter().collect(),
                    missing: (!there).then_some(0).into_iter().collect(),
                    passes: None,
                    open,
                    children,
                    since: None,
                    place,
                })
            }
            PanelOf::Absent => None,
        }
    }

    /// The `rows` of the collection at `place` that its panel shows, whose filter is `named`; none
    /// while nothing is filtered.
    fn let_through(&self, place: &Spot, rows: &Rows, named: &str) -> Option<List<usize>> {
        let passes = (*place == self.spot).then(|| self.passes()).flatten();
        if named.is_empty() {
            return passes.cloned();
        }
        let holds = |at: &usize| {
            let row = rows.get(*at);
            row.is_some_and(|row| matches(&row.id, named, false))
        };
        Some(match passes {
            Some(passes) => passes.iter().copied().filter(holds).collect(),
            None => (0..rows.len()).filter(holds).collect(),
        })
    }

    /// Writes the text of each of `panels` that shows JSON, and lets go of those of the others.
    pub fn write_panels(&mut self, panels: &[Panel]) {
        let mut texts = std::mem::take(&mut self.sights.texts);
        texts.resize(panels.len(), None);
        for (panel, there) in panels.iter().zip(&mut texts) {
            let of = panel.of.place().filter(|_| panel.view == PanelView::Json);
            let Some(of) = of else {
                *there = None;
                continue;
            };
            let mut text = there.take().filter(|text| text.of == of);
            let text = text.take().unwrap_or_else(|| PanelText::new(of));
            *there = Some(self.written_of(text, panel));
        }
        self.sights.texts = texts;
    }

    fn written_of(&mut self, mut text: PanelText, panel: &Panel) -> PanelText {
        self.sights.written = self.sights.written.wrapping_add(1);
        let state = self.sights.written;
        match &panel.of {
            PanelOf::Documents(place) => self.write_rows(&mut text, place, &panel.filter, state),
            PanelOf::Document { row, .. } | PanelOf::Value { row, .. } => {
                text.write_one(&panel.of, row, &self.this, state);
            }
            PanelOf::Absent => {}
        }
        text
    }

    /// Writes the documents of `place` that the filter `named` lets through, those alone that came
    /// since it was written last.
    fn write_rows(&self, text: &mut PanelText, place: &Spot, named: &str, state: u64) {
        let Some(table) = self.table_of(place) else {
            return;
        };
        let (rows, base) = (table.rows(), state_of(table));
        let form = text.view.form;
        let before = match &text.source {
            Some(Source::Rows {
                base: was,
                named: then,
                count,
            }) if *was == base && then == named => Some(*count),
            _ => None,
        };
        if before == Some(rows.len()) && text.is_written() {
            return;
        }
        let kept = text.written.take().filter(|it| it.form() == form);
        let (from, mut written) = match before.zip(kept) {
            Some((count, kept)) => (count, kept),
            None => (0, ListedJson::new(form, self.this.clone())),
        };
        let passes = self.let_through(place, rows, named);
        let new = (from..).zip(rows.iter_from(from));
        let new = new
            .filter(|(at, _)| !table.missing().contains(at))
            .filter(|(at, _)| passes.as_ref().is_none_or(|it| it.contains(at)));
        written.add(new.map(|(_, row)| row));
        if written.is_large() {
            text.view.prepare_listed(state, written.widest());
        } else {
            text.view.prepare_text(state, written.text(), &self.this);
        }
        text.source = Some(Source::Rows {
            base,
            named: named.to_owned(),
            count: rows.len(),
        });
        text.written = Some(written);
    }

    /// The text of the panel at `level`, while it shows JSON.
    #[must_use]
    pub fn panel_text(&self, level: usize) -> Option<&PanelText> {
        self.sights.texts.get(level)?.as_ref()
    }

    pub fn panel_text_mut(&mut self, level: usize) -> Option<&mut PanelText> {
        self.sights.texts.get_mut(level)?.as_mut()
    }

    /// How many documents arrived that cannot be read and that the panel in use would show, were
    /// they read (SEC-061): in a tree also what is below its documents.
    pub(super) fn unread_in_use(&self) -> u64 {
        let level = self.focused_panel();
        let Some(place) = self.place_at(level) else {
            return 0;
        };
        match self.panel_path().view(level) {
            PanelView::Tree => self.unread_with_below(&place),
            PanelView::List | PanelView::Table | PanelView::Json => self.unread_at(&place),
        }
    }

    /// The same of the collection at `place` alone; none are of a document.
    fn unread_at(&self, place: &Spot) -> u64 {
        match self.deeper(Some(place)) {
            None => self.unread(),
            Some(place) if place.kind() == SpotKind::Collection => self.unread_in(place),
            Some(_) => 0,
        }
    }

    /// The same with all that is loaded below what is at `place`, however the tab shows it.
    pub(super) fn unread_with_below(&self, place: &Spot) -> u64 {
        let deeper = match self.deeper(Some(place)) {
            None => self.below.unread(),
            Some(place) => self.below.unread_in(place),
        };
        self.unread_at(place).saturating_add(deeper)
    }

    /// Whether what is at `spot`, a collection or a document, is among what is loaded.
    pub(in super::super) fn has_loaded(&self, spot: &Spot) -> bool {
        self.has_documents_of(spot) || self.document_here(spot).is_some()
    }
}
