//! What becomes of all that was read through a connection that leads elsewhere by now (LOC-041).
//!
//! An import, an edit, another window or the command line can turn a connection into another
//! project's, or have it lead to an emulator in place of the real project, under the same ID. What
//! was read before is of other documents then, whatever their paths say. None of it is shown any
//! more, so that nothing is done to what is there now on the strength of it; the tabs stay, with
//! their queries, and say why they are empty. What was typed is the user's own and stays until they
//! let it go (UX-365).

use firecraft_engine::LeadsTo;
use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;

use super::edit::Edit;
use super::halted::Halted;
use super::spot::Spot;
use super::{Content, Firestore};
use crate::app::connections::Connections;
use crate::app::workspace::model::{TabId, Workspace};
use crate::status::Status;

impl Firestore {
    /// Looks where each connection leads now, and drops what was read where it led before.
    pub(super) fn follow_leads(&mut self, workspace: &Workspace, connections: &Connections) {
        for view in connections.listed() {
            let now = LeadsTo::of(view);
            match self.leads.get(&view.id) {
                Some(was) if *was == now => {}
                Some(was) => {
                    let was = was.clone();
                    self.leads.insert(view.id.clone(), now.clone());
                    self.leads_elsewhere(workspace, &view.id, &was, &now);
                }
                // A connection that is not listed for a while is compared with what it was before.
                None => {
                    self.leads.insert(view.id.clone(), now);
                }
            }
        }
    }

    fn leads_elsewhere(&mut self, workspace: &Workspace, id: &str, was: &LeadsTo, now: &LeadsTo) {
        let halted = || Halted::leads_elsewhere(was, now);
        let of = |spot: &Spot| spot.connection == id;
        let this = |spot: &Spot| DatabaseName::new(now.project(), &spot.database);
        for content in self.tabs.values_mut() {
            let spot = content.spot();
            let Some(this) = this(spot).filter(|_| of(spot)) else {
                continue;
            };
            match content {
                Content::Collection(collection) => {
                    **collection = collection.led_elsewhere(this, halted());
                }
                Content::Document(document) => {
                    **document = document.led_elsewhere(this, Some(halted()));
                }
            }
        }
        let peeked = self.peek.as_mut();
        if let Some(peek) = peeked
            && let Some(spot) = peek.shown_document().map(|it| it.spot())
            && let Some(this) = this(spot).filter(|_| of(spot))
        {
            peek.led_elsewhere(this, halted());
        }
        let kept = std::mem::take(&mut self.kept).into_iter();
        let kept = kept.filter_map(|((tab, spot), kept)| {
            let kept = if of(&spot) {
                kept.moved(&spot, &this(&spot)?)
            } else {
                kept
            };
            Some(((tab, spot), kept))
        });
        self.kept = kept.collect();
        self.remembered.leads_elsewhere(id);
        // What the navigator listed is listed anew when it is unfolded.
        self.databases.remove(id);
        self.services.remove(id);
        self.open.retain(|spot| !of(spot));
        self.typed.retain(|spot| !of(spot));
        self.counts.retain(|spot| !of(spot));
        self.saving.retain(|(spot, _)| !of(spot));
        self.unsaved.retain(|spot, _| !of(spot));
        let tabs = workspace.tabs().into_iter();
        let shown: Vec<Spot> = tabs
            .filter_map(|tab| Spot::of(&tab.visit().place))
            .collect();
        self.listed
            .retain(|spot, _| !of(spot) || shown.contains(spot));
        for listed in self.listed.iter_mut().filter(|(spot, _)| of(spot)) {
            *listed.1 = listed.1.led_elsewhere(halted());
        }
        self.closes_questions(id);
        self.library.leads_elsewhere(id);
        self.writing.leads_elsewhere(id, now);
    }

    /// Closes what is asked before a query runs through the connection `id`: what it names was read
    /// elsewhere. Nothing of it was sent.
    fn closes_questions(&mut self, id: &str) {
        let asks = self
            .asking
            .as_ref()
            .is_some_and(|it| it.at.connection == id);
        let chooses = self.choosing.as_ref().is_some_and(|it| it.names(id));
        if asks {
            self.asking = None;
            self.opening = None;
            self.preset = None;
        }
        if chooses {
            self.choosing = None;
        }
        if asks || chooses {
            self.writing.say(
                Status::Warning,
                tr!("Nothing was run: the connection leads elsewhere now. Run it again."),
            );
        }
    }

    /// The edit that `tab` has though it shows its document no more: the connection leads elsewhere
    /// since it was begun. It is there to be copied and discarded, or saved if the connection leads
    /// back by now.
    #[must_use]
    pub fn left_edit(&self, tab: TabId) -> Option<&Edit> {
        let emptied = match self.tabs.get(&tab) {
            Some(Content::Collection(collection)) => !collection.is_read(),
            Some(Content::Document(document)) => document.found().is_none(),
            None => false,
        };
        let mut edits = self.writing.edits().iter().filter(|edit| edit.tab == tab);
        edits.find(|edit| edit.is_elsewhere() || (emptied && edit.is_unsaved()))
    }
}
