//! What becomes of an open question about a connection that changed meanwhile (LOC-041, SEC-110,
//! SEC-131).
//!
//! An import, another window or the command line can turn a connection into another project's under
//! the same ID, while a question about it is open. The answer would then protect, unprotect or
//! remove something else than was asked about: databases of two projects have the same names. So the
//! question closes and says so. What a removal takes with it can change too, when another connection
//! begins or ends to share a credential: that question is asked anew, and so is each one that shows a
//! connection under another name or environment tag than it has now. A change of a connection that it
//! neither shows nor counts leaves it as it is. The engine holds the same,
//! since each answer states the place and the tag it was given for.

use firecraft_engine::LeadsTo;
use firecraft_engine::connections::view::ConnectionView;

use super::Front;
use crate::app::confirming::{Asked, Said, leads_elsewhere, shows};
use crate::app::view::Load;

impl Front {
    /// Closes, or asks anew, the open questions whose connections are not what they were.
    pub(super) fn follow_questions(&mut self) {
        if !matches!(self.connections.load(), Some(Load::Ready(_))) {
            return;
        }
        let connections = &self.connections;
        let elsewhere = |view: &ConnectionView| {
            let now = connections.get(&view.id);
            now.is_some_and(|now| leads_elsewhere(view, now))
        };
        let mut closed = Vec::new();
        let marked = self.marking.asked.as_ref();
        let of_mark = marked.and_then(|on| Some((connections.get(&on.connection)?, &on.leads)));
        if let Some((now, _)) = of_mark.filter(|(now, leads)| LeadsTo::of(now) != **leads) {
            closed.push(now.name.clone());
            self.marking.asked = None;
        }
        if let Some(target) = self.home.removing.target.clone().filter(elsewhere) {
            self.home.cancel_remove();
            closed.push(target.name);
        }
        let credential = self.editing.credential.target.clone();
        if let Some((target, _)) = credential.filter(|(target, _)| elsewhere(target)) {
            self.editing.credential.cancel();
            closed.push(target.name);
        }
        closed.extend(self.overview.close_elsewhere(connections));
        closed.extend(self.saving.close_elsewhere(connections));
        for name in closed {
            self.marking.closed(&name);
        }
        let mark = self.marking.asks_anew(connections);
        if self.overview.asks_anew(connections) || mark {
            self.asked_anew = self.asked_anew.wrapping_add(1);
        }
        self.ask_removals_again();
    }

    /// Asks once more what a removal does, when something that the question says changed since.
    fn ask_removals_again(&mut self) {
        if self.asked_of_removal().is_none() {
            self.said = None;
            return;
        }
        let now = self.said_of_removal();
        let before = self.said.replace(now.clone());
        // A connection that changed before the question was looked at for the first time is not in
        // `before`.
        let asked = self.asked_of_removal();
        let mut targets = asked.removal.into_iter().chain(asked.credential);
        let is_other = targets.any(|asked| {
            let now = self.connections.get(&asked.id);
            now.is_some_and(|now| !shows(asked, now))
        });
        if !is_other && !before.is_some_and(|before| before.is_other(&now)) {
            return;
        }
        self.asked_anew = self.asked_anew.wrapping_add(1);
        let engine = &self.engine;
        let shown = self.home.removing.target.as_ref();
        if let Some(view) = shown.and_then(|it| self.connections.get(&it.id)) {
            self.home.ask_again(engine, view);
        }
        let shown = self.editing.credential.target.as_ref();
        let shown = shown.map(|(view, removal)| (view.id.clone(), *removal));
        if let Some((id, removal)) = shown
            && let Some(view) = self.connections.get(&id)
        {
            self.editing.credential.ask(engine, view, removal);
        }
        self.accounts.ask_again(engine);
    }

    /// What the open questions about a removal are about.
    fn asked_of_removal(&self) -> Asked<'_> {
        let credential = self.editing.credential.target.as_ref();
        let account = self.accounts.sign_out.target.as_ref();
        Asked {
            removal: self.home.removing.target.as_ref(),
            credential: credential.map(|(view, _)| view),
            account: account.map(|account| account.id.as_str()),
        }
    }

    fn said_of_removal(&self) -> Said {
        let connections = &self.connections;
        let misses_some = connections.misses_some();
        Said::of(self.asked_of_removal(), connections.listed(), misses_some)
    }
}
