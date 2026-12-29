//! What is asked before something takes documents with unsaved changes away (UX-365): save them,
//! discard the changes, or stay. What was asked for goes on only once every change was saved.

use firecraft_i18n::tr;

use super::firestore::Reading;
use super::firestore::document::Document;
use super::firestore::edit::Edit;
use super::firestore::spot::Spot;
use super::{Action, Front};
use crate::app::layout::LayoutClass;
use crate::app::workspace::model::{TabId, Target};

/// What waits for the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
enum After {
    Act(Box<Action>, LayoutClass),
    Quit,
    /// Nothing: the changes themselves are to be dropped.
    Nothing,
}

/// The question that is open.
#[derive(Debug)]
pub struct Leaving {
    /// Which question it is: an answer names it.
    pub number: u64,
    after: After,
    edits: Vec<u64>,
    /// A new document is typed, which can only be discarded here.
    pub new: bool,
    /// The user chose to save, or to wait for what is under way.
    pub waits: bool,
}

/// How a question about leaving is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    Save,
    Discard,
    Stay,
}

/// One of the documents a question names.
pub struct Named {
    pub path: String,
    /// What is under way, or why it cannot be saved from here.
    pub note: Option<String>,
}

impl Leaving {
    #[must_use]
    pub const fn quits(&self) -> bool {
        matches!(self.after, After::Quit)
    }

    /// Whether the user asked to drop the changes, and nothing else.
    #[must_use]
    pub const fn drops(&self) -> bool {
        matches!(self.after, After::Nothing)
    }
}

/// Why an edit cannot be saved before it is left; none when it can, or is being saved.
fn hindrance(edit: &Edit) -> Option<String> {
    if edit.is_saving() {
        return Some(tr!("It is being saved now."));
    }
    if edit.is_unknown().is_some() {
        return Some(tr!("It is not known whether its last save arrived."));
    }
    if edit.meanwhile().is_some() {
        return Some(tr!("It changed meanwhile, and waits for your choice."));
    }
    if edit.is_elsewhere() {
        return Some(tr!(
            "It cannot be saved: the connection leads elsewhere now than when it was opened."
        ));
    }
    let verdict = edit.verdict();
    let fault = verdict.fault.as_ref()?;
    Some(tr!(
        "It cannot be saved: {reason}",
        reason = fault.said.clone()
    ))
}

impl Front {
    /// The open question before leaving.
    #[must_use]
    pub const fn leaving(&self) -> Option<&Leaving> {
        self.leaving.as_ref()
    }

    /// The documents it names.
    #[must_use]
    pub fn left_behind(&self) -> Vec<Named> {
        let Some(leaving) = &self.leaving else {
            return Vec::new();
        };
        let edits = leaving.edits.iter();
        let edits = edits.filter_map(|number| self.firestore.writing.edit(*number));
        edits
            .map(|edit| Named {
                path: edit.path().format(),
                note: hindrance(edit),
            })
            .collect()
    }

    /// What goes with the changes that the user asked to drop.
    #[must_use]
    pub fn what_drops(&self) -> String {
        let edits = self.leaving.iter().flat_map(|leaving| &leaving.edits);
        let mut edits = edits.filter_map(|number| self.firestore.writing.edit(*number));
        if edits.all(|edit| edit.was_saved() == Some(false)) {
            tr!("What you typed is not saved, and cannot be brought back.")
        } else {
            tr!(
                "What you typed goes from here, and cannot be brought back. What was saved of it \
                 already is not taken back."
            )
        }
    }

    /// Whether a save under way is only waited for.
    #[must_use]
    pub fn only_waits(&self) -> bool {
        self.leaving.as_ref().is_some_and(|leaving| {
            let mut edits = leaving.edits.iter();
            !leaving.new
                && edits.all(|number| {
                    let edit = self.firestore.writing.edit(*number);
                    edit.is_none_or(Edit::is_saving)
                })
        })
    }

    /// Why **Save** is not offered; none when it is.
    #[must_use]
    pub fn why_not_saved(&self) -> Option<String> {
        let leaving = self.leaving.as_ref()?;
        if leaving.new {
            return Some(tr!(
                "The new document is created from its own dialog. Stay to go on with it."
            ));
        }
        let mut edits = leaving.edits.iter();
        edits.find_map(|number| {
            let edit = self.firestore.writing.edit(*number)?;
            if edit.is_saving() {
                None
            } else {
                hindrance(edit)
            }
        })
    }

    /// The tabs whose unsaved edits `action` would take away.
    fn tabs_left(&self, action: &Action) -> Vec<TabId> {
        let of = |connection: &str| {
            let tabs = self.workspace.tabs().into_iter();
            let tabs = tabs.filter(|tab| tab.visit().place.connection == connection);
            tabs.map(|tab| tab.id()).collect()
        };
        let replaced = |spot: &Spot| match self.workspace.target(&spot.place(), false) {
            Target::Replace(tab) => vec![tab],
            Target::Focus(_) | Target::Add => Vec::new(),
        };
        match action {
            Action::CloseTab(tab)
            | Action::SetConnection(tab, _)
            | Action::SetDatabase(tab, _)
            | Action::Firestore(
                Reading::Refresh(tab)
                | Reading::Clear(tab)
                | Reading::Run(tab)
                | Reading::RunFilter(tab)
                | Reading::SortOnServer(tab, ..)
                | Reading::Load(tab)
                | Reading::ShowMissing(tab, _)
                | Reading::Again(tab),
            ) => vec![*tab],
            // Where there is nowhere to go, nothing is left.
            Action::Firestore(Reading::Back(tab)) => {
                let tab = self.workspace.tab(*tab);
                let tab = tab.filter(|tab| tab.can_go_back());
                tab.map(|tab| tab.id()).into_iter().collect()
            }
            Action::Firestore(Reading::Forward(tab)) => {
                let tab = self.workspace.tab(*tab);
                let tab = tab.filter(|tab| tab.can_go_forward());
                tab.map(|tab| tab.id()).into_iter().collect()
            }
            Action::CloseTabs(tabs) => tabs.clone(),
            Action::Firestore(Reading::Open(spot) | Reading::OpenTyped(spot)) => replaced(spot),
            Action::RemoveConnection(id) => of(id),
            Action::EraseAllData => {
                let tabs = self.workspace.tabs().into_iter();
                tabs.map(|tab| tab.id()).collect()
            }
            _ => Vec::new(),
        }
    }

    fn edits_of(&self, tabs: Option<&[TabId]>) -> Vec<u64> {
        let edits = self.firestore.writing.edits().iter();
        edits
            .filter(|edit| tabs.is_none_or(|tabs| tabs.contains(&edit.tab)) && edit.would_be_lost())
            .map(|edit| edit.number)
            .collect()
    }

    fn ask_leaving(&mut self, after: After, edits: Vec<u64>, new: bool) {
        self.dialogs = self.dialogs.saturating_add(1);
        self.leaving = Some(Leaving {
            number: self.dialogs,
            after,
            edits,
            new,
            waits: false,
        });
    }

    /// Asks first when `action` would lose what is not saved. Whether it does.
    pub(super) fn asks_first(&mut self, action: &Action, class: LayoutClass) -> bool {
        let edits = self.edits_of(Some(&self.tabs_left(action)));
        if edits.is_empty() {
            return false;
        }
        self.ask_leaving(After::Act(Box::new(action.clone()), class), edits, false);
        true
    }

    /// Asks before what is typed in the edit `number` is dropped.
    pub fn ask_discard(&mut self, number: u64) {
        let edit = self.firestore.writing.edit(number);
        if edit.is_some_and(|edit| !edit.is_saving()) {
            self.ask_leaving(After::Nothing, vec![number], false);
        }
    }

    /// Whether something typed is not saved, in any tab or as a new document: what a browser is to
    /// ask about before the page is left. Like [`Edit::is_unsaved`], it is asked with every key.
    #[must_use]
    pub fn holds_unsaved(&self) -> bool {
        let writing = &self.firestore.writing;
        writing.edits().iter().any(Edit::is_unsaved) || writing.is_making()
    }

    /// Whether closing now would lose something: what was typed and not saved, or a change on its
    /// way that is not one of `given_up`.
    fn would_lose(&self, given_up: &[u64]) -> bool {
        let writing = &self.firestore.writing;
        let mut edits = writing.edits().iter();
        edits.any(|edit| edit.would_be_lost() && !edit.is_saving())
            || writing.is_making()
            || writing.under_way().iter().any(|it| !given_up.contains(it))
    }

    /// The user closes the application. Whether it may close at once; otherwise it is asked, or
    /// the open tabs are being saved, and [`Front::quits`] says when it may.
    pub fn may_quit(&mut self) -> bool {
        // What is asked about something else gives way to this.
        self.leaving = None;
        // Asked a second time, it does not wait for the open tabs any more.
        let again = self.ending.take();
        let waits = again.is_none();
        self.closes_anew();
        self.quits || self.can_end(again.unwrap_or_default(), waits)
    }

    /// Closes the application, unless there is something to ask or to wait for first.
    fn end(&mut self, given_up: Vec<u64>) {
        self.quits = self.quits || self.can_end(given_up, true);
    }

    /// The one place that says that the application may close. Whatever led here, it looks first
    /// at what is not saved now, and asks where that is anything; what the user does not wait for
    /// is `given_up`. Then the open tabs are saved, which takes a moment and no answer, and in
    /// which the user can go on typing: so it comes here again when that is over.
    fn can_end(&mut self, given_up: Vec<u64>, waits: bool) -> bool {
        if self.would_lose(&given_up) {
            self.closes_anew();
            // Another question that was asked meanwhile is answered first, and does not close it.
            if self.leaving.is_none() {
                let edits = self.edits_of(None);
                let new = self.firestore.writing.is_making();
                self.ask_leaving(After::Quit, edits, new);
            }
            return false;
        }
        if waits && self.save_session_last() {
            self.ending = Some(given_up);
            return false;
        }
        true
    }

    /// Goes on closing, when that waited for the open tabs to be saved.
    pub(super) fn follow_ending(&mut self) {
        if let Some(given_up) = self.ending.take() {
            self.end(given_up);
        }
    }

    /// Whether the application is to close now, as was asked.
    #[must_use]
    pub const fn quits(&self) -> bool {
        self.quits
    }

    /// Answers the question `number`.
    pub fn answer_leaving(&mut self, number: u64, answer: Leave) {
        let only_waits = self.only_waits();
        let Some(leaving) = self.leaving.as_mut().filter(|it| it.number == number) else {
            return;
        };
        match answer {
            Leave::Stay => self.leaving = None,
            // Only what is on its way is left, and the user does not wait for it.
            Leave::Discard if only_waits && leaving.quits() => {
                self.leaving = None;
                let given_up = self.firestore.writing.under_way();
                self.end(given_up);
            }
            Leave::Discard => {
                let edits = leaving.edits.clone();
                if leaving.new {
                    self.firestore.writing.drop_making();
                }
                for edit in edits {
                    self.firestore.writing.discard(edit);
                }
                // What is on its way is waited for: it cannot be called back.
                if let Some(leaving) = &mut self.leaving {
                    leaving.waits = true;
                    leaving.new = false;
                }
                self.follow_leaving();
            }
            Leave::Save => {
                if leaving.new {
                    return;
                }
                leaving.waits = true;
                let edits = leaving.edits.clone();
                let sent = self
                    .firestore
                    .save_edits(&self.engine, &self.connections, &edits);
                if !sent {
                    self.leaving = None;
                }
                self.follow_leaving();
            }
        }
        self.mark_unsaved();
    }

    /// Goes on with what was asked for once nothing would be lost by it.
    pub(super) fn follow_leaving(&mut self) {
        let writing = &self.firestore.writing;
        let Some(leaving) = &mut self.leaving else {
            return;
        };
        // The new document was created meanwhile, or let go.
        leaving.new &= writing.is_making();
        let left: Vec<&Edit> = leaving
            .edits
            .iter()
            .filter_map(|number| writing.edit(*number))
            .collect();
        let over = left.is_empty() && !leaving.new;
        if over {
            // Quitting waits for every change that is on its way.
            if leaving.quits() && writing.is_busy() {
                return;
            }
            let Some(leaving) = self.leaving.take() else {
                return;
            };
            // Without an answer, all of it was saved or let go elsewhere, and nothing is done
            // that the user did not see through.
            match leaving.after {
                _ if !leaving.waits => {}
                After::Nothing => {}
                After::Quit => self.end(Vec::new()),
                After::Act(action, class) => self.perform(*action, class),
            }
        } else if leaving.waits && !left.iter().any(|edit| edit.is_saving()) {
            // One was not saved: what was asked for does not go on.
            self.leaving = None;
        }
    }

    /// Marks the tabs that hold unsaved changes. A view calls it when something was typed.
    pub fn mark_unsaved(&mut self) {
        let tabs: Vec<TabId> = self.workspace.tabs().iter().map(|tab| tab.id()).collect();
        for tab in tabs {
            let mut edits = self.firestore.writing.edits().iter();
            // The document's own tab shows the edit too, wherever it was begun.
            let shown = self.firestore.document(tab).map(Document::spot);
            let unsaved = edits.any(|edit| {
                let there = shown == Some(edit.spot()) && !edit.is_elsewhere();
                (edit.tab == tab || there) && edit.is_unsaved()
            });
            self.workspace.set_unsaved(tab, unsaved);
        }
    }
}
