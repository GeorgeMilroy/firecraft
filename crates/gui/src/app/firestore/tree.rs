//! What is done with the nodes of a tree: loading what is below a document or a collection
//! (UX-110), expanding and collapsing everything below a node, and the width of the names
//! (UX-208).

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::{Collection, Expansion, TreeDeed};
use firecraft_ui_core::app::front::firestore::columns::Arrange;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::tree_nodes::{NodePath, Step, holders, holders_in};
use firecraft_ui_core::dates::number;
use gpui::{Context, Window};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::panes::Way;
use super::show::NAME;
use super::tab::read;
use crate::components::button::{Button, Height, Kind};
use crate::icons::Icon;

/// What waits for the user before **Expand all** goes on: how many requests it needs now, and
/// above how many it asks again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct Asked {
    pub tab: TabId,
    pub sent: usize,
    pub due: usize,
    pub up_to: usize,
}

impl AppView {
    fn node_at(&self, tab: TabId, way: Way, row: usize) -> Option<NodePath> {
        self.nodes_in(tab, way)?.path(row)
    }

    /// Loads what comes next below `node` of the tree `way`.
    pub(super) fn load_below(
        &mut self,
        tab: TabId,
        way: Way,
        node: NodePath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let deed = TreeDeed::Load(self.place_in_panel(tab, way), node);
        self.perform(read(Reading::Tree(tab, deed)), window, cx);
    }

    /// Expands everything below the node at `row`. In the tab of a document that reads nothing.
    fn expand_all(
        &mut self,
        tab: TabId,
        (way, row): (Way, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node) = self.node_at(tab, way, row) else {
            return;
        };
        if self.front.firestore.collection(tab).is_some() {
            let limit = self.front.preferences().expand_requests;
            let deed = TreeDeed::ExpandAll(self.place_in_panel(tab, way), node, limit);
            self.perform(read(Reading::Tree(tab, deed)), window, cx);
            return;
        }
        let below = self.held_below(tab, row, &node);
        if let Some(document) = self.front.firestore.document_mut(tab) {
            document.open.extend(below);
        }
        self.folded(tab, window, cx);
    }

    /// The nodes in and below the one at `row` of the tab of a document that hold others.
    fn held_below(&self, tab: TabId, row: usize, node: &NodePath) -> Vec<NodePath> {
        let mut below = Vec::new();
        if let Some(nodes) = self.nodes_in(tab, Way::Tree) {
            if let Some(value) = nodes.value(row) {
                holders_in(value, node, &mut below);
            } else if let Some(document) = nodes.document(row) {
                holders(document.row, node, &mut below);
            }
        }
        below
    }

    fn collapse_all(
        &mut self,
        tab: TabId,
        (way, row): (Way, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node) = self.node_at(tab, way, row) else {
            return;
        };
        let place = self.place_in_panel(tab, way);
        let state = &mut self.front.firestore;
        if let Some(collection) = state.collection_mut(tab) {
            collection.collapse_all(place.as_ref(), &node);
        } else if let Some(document) = state.document_mut(tab) {
            document.open.retain(|open| !open.is_in(&node));
        }
        self.folded(tab, window, cx);
    }

    /// What the menu of the node at `row` offers for what is below it.
    pub(super) fn below_offers(&self, tab: TabId, way: Way, row: usize) -> Vec<Offer> {
        let (Some(node), Some(pointed)) =
            (self.node_at(tab, way, row), self.pointed(tab, way, row))
        else {
            return Vec::new();
        };
        if let Some(Step::Status) = node.steps().last() {
            return Vec::new();
        }
        let state = &self.front.firestore;
        let (needs, is_open) = if let Some(collection) = state.collection(tab) {
            let place = self.place_in_panel(tab, way);
            let open = collection.open_in(place.as_ref());
            let is_open = open.is_some_and(|open| open.iter().any(|open| open.is_in(&node)));
            (collection.expanding_needs(place.as_ref(), &node), is_open)
        } else if let Some(document) = state.document(tab) {
            let holds = !self.held_below(tab, row, &node).is_empty();
            let is_open = document.open.iter().any(|open| open.is_in(&node));
            (holds.then_some(0), is_open)
        } else {
            return Vec::new();
        };
        let to_collapse = pointed.clone();
        let expand = Deed::does(
            tr!("Expand all"),
            Some(Icon::ListTree),
            move |this, window, cx| {
                if let Some(row) = this.found_again(&pointed, window, cx) {
                    this.expand_all(tab, (way, row), window, cx);
                }
            },
        )
        .unless(
            needs
                .is_none()
                .then(|| tr!("There is nothing below it to expand.")),
        );
        let expand = match needs {
            Some(needs) if needs > 0 => expand.note(tr!(
                one: "Sends {count} request now. Deeper levels may need more.",
                other: "Sends {count} requests now. Deeper levels may need more.",
                count = needs
            )),
            _ => expand,
        };
        let collapse = Deed::does(
            tr!("Collapse all"),
            Some(Icon::ChevronUp),
            move |this, window, cx| {
                if let Some(row) = this.found_again(&to_collapse, window, cx) {
                    this.collapse_all(tab, (way, row), window, cx);
                }
            },
        )
        .unless((!is_open).then(|| tr!("It is not expanded.")));
        vec![expand.into(), collapse.into()]
    }

    /// Loading what the line at `row` says is not loaded.
    pub(super) fn load_offer(&self, tab: TabId, way: Way, row: usize) -> Option<Offer> {
        let nodes = self.nodes_in(tab, way)?;
        nodes.to_load(row)?;
        let pointed = self.pointed(tab, way, row)?;
        let label = if nodes.is_group(row) {
            tr!("Load its documents")
        } else {
            tr!("Load")
        };
        let load = Deed::does(label, Some(Icon::RefreshCw), move |this, window, cx| {
            let Some(row) = this.found_again(&pointed, window, cx) else {
                return;
            };
            let nodes = this.nodes_in(tab, way);
            if let Some(node) = nodes.and_then(|nodes| nodes.to_load(row)) {
                this.load_below(tab, way, node, window, cx);
            }
        });
        Some(load.into())
    }

    /// The question of **Expand all** in the tab in front.
    pub(in crate::app) fn expansion_asked(&self) -> Option<Asked> {
        let tab = self.front.workspace.focused_tab()?.id();
        match self.front.firestore.collection(tab)?.expansion()? {
            Expansion::Asks { sent, due, up_to } => Some(Asked {
                tab,
                sent,
                due,
                up_to,
            }),
            Expansion::Runs { .. } => None,
        }
    }

    /// What is being loaded below the documents of `collection`, and what stops it.
    pub(super) fn below_progress(
        &self,
        tab: TabId,
        collection: &Collection,
        cx: &mut Context<Self>,
    ) -> Option<(String, Button)> {
        if !collection.is_loading_below() {
            return None;
        }
        let said = match collection.expansion() {
            Some(Expansion::Runs { sent, due }) => tr!(
                "Expanding: request {number} of at least {all}",
                number = number(sent),
                all = number(sent.saturating_add(due))
            ),
            Some(Expansion::Asks { .. }) => tr!("Expand all waits for your answer"),
            None => tr!("Loading what is below"),
        };
        let stop = Button::new("stop-below", tr!("Stop"))
            .stops()
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .on_click(self.on(read(Reading::Tree(tab, TreeDeed::Stop)), cx));
        Some((said, stop))
    }

    /// The user made the column `name` of the tree `way` this wide, in points, or gave it back to
    /// what it shows.
    pub(super) fn set_name_width(
        &mut self,
        tab: TabId,
        way: Way,
        (name, width): (&str, Option<f32>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if name != NAME {
            return;
        }
        // Only the documents of a collection have a layout that is kept.
        let place = match way {
            Way::Panel(level) => self.listed_in(tab, level),
            _ => None,
        };
        if matches!(way, Way::Panel(_)) && place.is_none() {
            self.set_panel_names(tab, way, width, window, cx);
            return;
        }
        if self.front.firestore.collection(tab).is_some() {
            let arrange = Reading::Arrange(tab, place, Arrange::NameWidth(width));
            self.perform(Action::Firestore(arrange), window, cx);
            return;
        }
        // The fields of one document have no layout of their own.
        if let Some(pane) = self.panes.get_mut(&tab) {
            pane.name_width = width;
        }
        self.settle(window, cx);
    }
}
