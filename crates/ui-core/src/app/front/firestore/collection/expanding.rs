//! **Expand all** and **Collapse all** on a node of the tree (UX-208). Expanding everything loads
//! what is below the node and was not loaded: one request after the other, so that it can be
//! stopped at any of them, and what came until then stays. It asks before it sends more than it may
//! without asking, and again where deeper levels turn out to need more than was agreed to.

use std::collections::VecDeque;

use firecraft_i18n::tr;
use firecraft_model::firestore::Value;

use super::super::running::{LargeRead, Reader};
use super::super::spot::{Spot, SpotKind};
use super::Collection;
use super::below::Arrived;
use crate::data_views::rows::DataRow;
use crate::data_views::tree_nodes::{NodePath, Step, holders, holders_in};

/// What a tree is asked for: that of the documents of the tab, or where a place is given that of
/// the collection or the document there, which a panel shows. A [`NodePath`] prints no name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeDeed {
    /// Loads what comes next below a document or a collection: the first page, or one more.
    Load(Option<Spot>, NodePath),
    /// Expands everything below a node, with this many requests before it asks.
    ExpandAll(Option<Spot>, NodePath, u32),
    /// Sends the requests that [`Expansion::Asks`] names, or does not.
    GoOn(bool),
    /// Stops what is being loaded in the tree. What was loaded stays.
    Stop,
}

/// Something to load: the node, and the path of what it is.
struct Due {
    node: NodePath,
    path: String,
    /// How much of what is directly below it was expanded.
    seen: usize,
}

/// How far expanding everything has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expansion {
    /// So many requests were sent, and so many more are known to be needed.
    Runs { sent: usize, due: usize },
    /// It waits for the user: so many requests are needed, and it asks again before it has sent
    /// more than `up_to`.
    Asks {
        sent: usize,
        due: usize,
        up_to: usize,
    },
}

/// Everything below a node is being expanded.
pub(super) struct Expanding {
    /// Of which tree, as in [`TreeDeed`].
    place: Option<Spot>,
    root: NodePath,
    due: VecDeque<Due>,
    sent: usize,
    /// How many requests are sent before it asks.
    limit: usize,
    agreed: usize,
    /// What was asked for last, until it has come.
    awaits: Option<Due>,
    /// How many documents it has read, by which the next page is judged (PRD-015).
    items: u64,
    confirmed: Option<LargeRead>,
    /// How many pages came since the tree was drawn last, and how many had come then.
    unseen: usize,
    seen: usize,
}

impl Expanding {
    pub(super) const fn root(&self) -> &NodePath {
        &self.root
    }

    pub(super) const fn place(&self) -> Option<&Spot> {
        self.place.as_ref()
    }

    /// How many requests are known to be needed.
    fn needs(&self) -> usize {
        self.due.len()
    }

    fn asks(&self) -> bool {
        self.awaits.is_none() && self.sent.saturating_add(self.needs()) > self.agreed
    }

    /// Whether the tree is to show what came: as often as makes the work for it grow with what
    /// there is and no faster, and always when it asks: nothing comes then until the user answers.
    fn shows(&mut self) -> bool {
        self.unseen = self.unseen.saturating_add(1);
        let shows = self.asks() || self.unseen > self.seen;
        if shows {
            self.seen = self.seen.saturating_add(self.unseen);
            self.unseen = 0;
        }
        shows
    }

    pub(super) fn renumber(&mut self, to: impl Fn(usize) -> usize) {
        // The nodes of the other trees do not begin at these rows.
        if self.place.is_some() {
            return;
        }
        let mut nodes = vec![&mut self.root];
        nodes.extend(self.due.iter_mut().map(|due| &mut due.node));
        nodes.extend(self.awaits.iter_mut().map(|due| &mut due.node));
        for node in nodes {
            if let Some(Step::Row(at)) = node.0.first_mut() {
                *at = to(*at);
            }
        }
    }
}

/// What is there to open and to load below a node.
#[derive(Default)]
struct Survey {
    open: Vec<NodePath>,
    due: Vec<Due>,
}

/// Where a node is: the document or the collection at this path, or a value.
enum At<'a> {
    Document(String, &'a DataRow),
    Collection(String),
    Value(&'a Value),
}

impl Collection {
    /// The place of a tree that is not that of the tab.
    fn other(&self, place: Option<Spot>) -> Option<Spot> {
        place.filter(|place| *place != self.spot)
    }

    fn at_node(&self, place: Option<&Spot>, node: &NodePath) -> Option<At<'_>> {
        let mut steps = node.steps().iter();
        let Some(Step::Row(at)) = steps.next() else {
            return None;
        };
        let mut here = match place.filter(|place| **place != self.spot) {
            None => {
                let row = self.rows().get(*at)?;
                At::Document(self.spot_of(*at)?.path()?.to_owned(), row)
            }
            Some(place) if place.kind() == SpotKind::Document => {
                let (row, _) = self.document_here(place).filter(|_| *at == 0)?;
                At::Document(place.path()?.to_owned(), row)
            }
            Some(place) => {
                let path = self.path_here(place)?;
                let (_, row) = self.below.documents(path, *at).next()?;
                At::Document(format!("{path}/{}", row.id), row)
            }
        };
        for step in steps {
            here = match (step, here) {
                (Step::Group(name), At::Document(path, _)) => {
                    At::Collection(format!("{path}/{name}"))
                }
                (Step::Row(at), At::Collection(path)) => {
                    let (_, row) = self.below.documents(&path, *at).next()?;
                    At::Document(format!("{path}/{}", row.id), row)
                }
                (Step::Field(name), At::Document(_, row)) => At::Value(row.fields.get(name)?),
                (Step::Field(name), At::Value(Value::Map(map))) => At::Value(map.get(name)?),
                (Step::Index(at), At::Value(Value::Array(items))) => At::Value(items.get(*at)?),
                _ => return None,
            };
        }
        Some(here)
    }

    /// The document or the collection that `node` of the tree of `place` is; none for a value.
    #[must_use]
    pub fn spot_of_node(&self, place: Option<&Spot>, node: &NodePath) -> Option<Spot> {
        match self.at_node(place, node)? {
            At::Document(path, _) | At::Collection(path) => Some(self.spot.at(path)),
            At::Value(_) => None,
        }
    }

    fn survey_document(&self, node: &NodePath, path: &str, row: &DataRow, into: &mut Survey) {
        holders(row, node, &mut into.open);
        self.survey_groups(node, path, 0, into);
        self.survey_rest(node, path, into);
    }

    fn survey_groups(&self, node: &NodePath, path: &str, from: usize, into: &mut Survey) {
        for name in self.below.groups(path, from) {
            let node = node.with(Step::Group(name.clone()));
            self.survey_collection(&node, &format!("{path}/{name}"), into);
        }
    }

    fn survey_collection(&self, node: &NodePath, path: &str, into: &mut Survey) {
        into.open.push(node.clone());
        self.survey_documents(node, path, 0, into);
        self.survey_rest(node, path, into);
    }

    fn survey_documents(&self, node: &NodePath, path: &str, from: usize, into: &mut Survey) {
        for (at, row) in self.below.documents(path, from) {
            let node = node.with(Step::Row(at));
            self.survey_document(&node, &format!("{path}/{}", row.id), row, into);
        }
    }

    /// What is still to load directly below `path`.
    fn survey_rest(&self, node: &NodePath, path: &str, into: &mut Survey) {
        if !self.below.is_whole(path) {
            into.due.push(Due {
                node: node.clone(),
                path: path.to_owned(),
                seen: self.below.len(path),
            });
        }
    }

    fn survey(&self, place: Option<&Spot>, node: &NodePath) -> Option<Survey> {
        let mut survey = Survey::default();
        match self.at_node(place, node)? {
            At::Document(path, row) => self.survey_document(node, &path, row, &mut survey),
            At::Collection(path) => self.survey_collection(node, &path, &mut survey),
            At::Value(value) => holders_in(value, node, &mut survey.open),
        }
        Some(survey)
    }

    /// How many requests expanding everything below `node` sends at least; none where there is
    /// nothing to expand.
    #[must_use]
    pub fn expanding_needs(&self, place: Option<&Spot>, node: &NodePath) -> Option<usize> {
        let survey = self.survey(place, node)?;
        (!survey.open.is_empty()).then_some(survey.due.len())
    }

    /// Loads what comes next below `node`.
    pub(in crate::app::front::firestore) fn load_below(
        &mut self,
        engine: &Reader,
        place: Option<&Spot>,
        node: &NodePath,
    ) {
        if let Some(spot) = self.spot_of_node(place, node)
            && self.below.load(engine, &spot, 0, None)
        {
            self.redraw_tree();
        }
    }

    /// Expands everything below `node`, loading what is not there, and asks when that needs more
    /// than `limit` requests.
    pub(in crate::app::front::firestore) fn expand_all(
        &mut self,
        engine: &Reader,
        place: Option<Spot>,
        node: NodePath,
        limit: u32,
    ) -> Option<String> {
        self.stop_expanding();
        let place = self.other(place);
        let survey = self.survey(place.as_ref(), &node)?;
        let limit = usize::try_from(limit).unwrap_or(usize::MAX).max(1);
        self.open_in_mut(place.as_ref())?.extend(survey.open);
        self.redraw_tree();
        self.expanding = Some(Expanding {
            place,
            root: node,
            due: survey.due.into(),
            sent: 0,
            limit,
            agreed: limit,
            awaits: None,
            items: 0,
            confirmed: None,
            unseen: 0,
            seen: 0,
        });
        self.expand_on(engine)
    }

    /// Sends the next request of the expansion, unless it waits for something. What to say when it
    /// has ended.
    fn expand_on(&mut self, engine: &Reader) -> Option<String> {
        let mut expanding = self.expanding.as_mut()?;
        while expanding.awaits.is_none() && !expanding.asks() {
            let Some(due) = expanding.due.pop_front() else {
                let sent = expanding.sent;
                self.expanding = None;
                self.redraw_tree();
                return (sent > 0).then(|| tr!("Everything below it is loaded and expanded."));
            };
            // One that is on its way already is waited for.
            let spot = self.spot.at(due.path.as_str());
            let (items, confirmed) = (expanding.items, expanding.confirmed);
            if self.below.load(engine, &spot, items, confirmed) {
                expanding.sent = expanding.sent.saturating_add(1);
                expanding.awaits = Some(due);
            } else if self.below.is_loading(&due.path) {
                expanding.awaits = Some(due);
            } else {
                // The user has loaded it meanwhile.
                self.expand_into(due);
            }
            expanding = self.expanding.as_mut()?;
        }
        None
    }

    /// Expands what has come directly below `due`, and goes on with what is below that.
    fn expand_into(&mut self, mut due: Due) {
        let mut survey = Survey::default();
        self.survey_groups(&due.node, &due.path, due.seen, &mut survey);
        self.survey_documents(&due.node, &due.path, due.seen, &mut survey);
        due.seen = self.below.len(&due.path);
        let place = self.expanding.as_ref().and_then(|it| it.place.clone());
        if let Some(open) = self.open_in_mut(place.as_ref()) {
            open.extend(survey.open);
        }
        let is_whole = self.below.is_whole(&due.path);
        if let Some(expanding) = &mut self.expanding {
            expanding.due.extend(survey.due);
            if !is_whole {
                expanding.due.push_front(due);
            }
        }
    }

    /// Answers whether so many requests are sent.
    pub(in crate::app::front::firestore) fn go_on_expanding(
        &mut self,
        engine: &Reader,
        go_on: bool,
    ) -> Option<String> {
        let expanding = self.expanding.as_mut().filter(|it| it.asks())?;
        if go_on {
            expanding.agreed = up_to(expanding);
            return self.expand_on(engine);
        }
        let sent = expanding.sent;
        self.expanding = None;
        self.redraw_tree();
        Some(if sent == 0 {
            tr!("Nothing was loaded. What was loaded before is expanded.")
        } else {
            tr!("Expand all has ended. What was loaded stays.")
        })
    }

    /// Stops what is loaded for the tree. Whether there was anything.
    pub(in crate::app::front::firestore) fn stop_below(&mut self) -> bool {
        let expanded = self.expanding.take().is_some();
        let stopped = self.below.stop_all();
        if expanded || stopped {
            self.redraw_tree();
        }
        expanded || stopped
    }

    /// Ends the expansion that is under way, with its request.
    fn stop_expanding(&mut self) {
        if let Some(due) = self.expanding.take().and_then(|it| it.awaits) {
            self.below.stop(&due.path);
        }
    }

    /// Closes `node` and everything below it, and ends what expands something of that.
    pub fn collapse_all(&mut self, place: Option<&Spot>, node: &NodePath) {
        let place = self.other(place.cloned());
        let expanding = self.expanding.as_ref().filter(|it| it.place == place);
        if expanding.is_some_and(|it| it.root.is_in(node) || node.is_in(&it.root)) {
            self.stop_expanding();
        }
        if let Some(open) = self.open_in_mut(place.as_ref()) {
            open.retain(|open| !open.is_in(node));
        }
        self.redraw_tree();
    }

    /// Takes in what came below the documents: whether a request ended, and what to say.
    pub(in crate::app::front::firestore) fn follow_below(
        &mut self,
        engine: &Reader,
    ) -> (bool, Option<String>) {
        if !self.below.is_busy() {
            return (false, None);
        }
        let arrived = self.below.follow(&self.this);
        let ended = !arrived.is_empty();
        if ended {
            self.agree();
        }
        let mut said = None;
        let mut shows = false;
        for page in arrived {
            let mut awaits = self.expanding.as_mut();
            let of_it = awaits.as_mut().is_some_and(|it| {
                let is_it = |due: &Due| due.path == page.path;
                it.awaits.as_ref().is_some_and(is_it)
            });
            if of_it {
                said = self.expand_with(engine, &page).or(said);
            }
            let drawn = self.expanding.as_mut().filter(|_| of_it && !page.halted);
            shows |= drawn.is_none_or(Expanding::shows);
        }
        if shows {
            self.redraw_tree();
        }
        (ended, said)
    }

    /// Goes on with the expansion after the `page` it waited for.
    fn expand_with(&mut self, engine: &Reader, page: &Arrived) -> Option<String> {
        if page.halted {
            // Where it asks before a large read, it goes on with the answer.
            if self.below.asks().is_some_and(|(path, _)| path == page.path) {
                return None;
            }
            self.expanding = None;
            return Some(tr!(
                "Expand all has ended: a request failed, and its node says why. What was loaded \
                 stays."
            ));
        }
        let expanding = self.expanding.as_mut()?;
        expanding.items = expanding.items.saturating_add(page.items);
        let due = expanding.awaits.take()?;
        self.expand_into(due);
        self.expand_on(engine)
    }

    /// Answers the question before a large read below a document. Whether there was one.
    pub(super) fn answer_below(&mut self, engine: &Reader, go_on: bool) -> bool {
        let Some(path) = self.below.asks().map(|(path, _)| path.to_owned()) else {
            return false;
        };
        let is_it = |due: &Due| due.path == path;
        let mut expanding = self.expanding.take();
        let mut of_it = expanding
            .as_mut()
            .filter(|it| it.awaits.as_ref().is_some_and(is_it));
        if let Some(asks) = self.below.answer(go_on) {
            let spot = self.spot.at(path.as_str());
            let mut items = 0;
            if let Some(expanding) = &mut of_it {
                expanding.confirmed = Some(asks);
                items = expanding.items;
            }
            self.below.load(engine, &spot, items, Some(asks));
            self.expanding = expanding;
        } else if of_it.is_none() {
            self.expanding = expanding;
        }
        self.redraw_tree();
        true
    }

    /// How far expanding everything has come, while it is under way.
    #[must_use]
    pub fn expansion(&self) -> Option<Expansion> {
        let expanding = self.expanding.as_ref()?;
        let (sent, due) = (expanding.sent, expanding.needs());
        Some(if expanding.asks() {
            Expansion::Asks {
                sent,
                due,
                up_to: up_to(expanding),
            }
        } else {
            Expansion::Runs { sent, due }
        })
    }
}

/// How many requests are sent before it asks again, once the user agrees.
fn up_to(expanding: &Expanding) -> usize {
    let needed = expanding.sent.saturating_add(expanding.needs());
    needed.saturating_add(expanding.limit)
}
