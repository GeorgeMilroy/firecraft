//! **Peek** (UX-312, FS-204): one document or one saved query, shown over the tab in front to be
//! read and nothing else. The tab keeps its query, its selection and its place.
//!
//! A document that the tab has loaded is shown as it is there. Any other costs one read: the
//! place that opens the peek says so before, or the peek itself does and waits.

use firecraft_engine::commands::saved_queries::{self, SavedQueryView};
use firecraft_engine::{Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;
use firecraft_model::firestore::query::{Query, read_query};

use super::document::{Document, Found};
use super::halted::Halted;
use super::running::Reader;
use super::spot::Spot;
use crate::app::following::ended;
use crate::app::view::{ErrorReport, Load, report, said};
use crate::app::workspace::model::{Place, TabId, Workspace};
use crate::wire;

/// What is peeked at.
pub enum Shows {
    Document(Box<Document>),
    Saved(Box<Saved>),
}

/// A saved query, which is read from this device.
pub struct Saved {
    pub id: String,
    running: Option<Invocation<saved_queries::GetOutput>>,
    /// The saved query with what it asks.
    pub read: Load<(SavedQueryView, Query)>,
}

/// See the module documentation.
pub struct Peek {
    /// The tab it lies over, and what that shows.
    over: (TabId, Place),
    /// Tells one peek from the next.
    number: u64,
    shows: Shows,
    /// It is shown as the tab had loaded it.
    from_tab: bool,
}

/// Neither what it shows nor where that is (SEC-091).
impl std::fmt::Debug for Peek {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("peek"))
            .field(wire!("from_tab"), &self.from_tab)
            .finish_non_exhaustive()
    }
}

/// The tab in front, with what it shows.
fn in_front(workspace: &Workspace) -> Option<(TabId, Place)> {
    let tab = workspace.focused_tab()?;
    Some((tab.id(), tab.visit().place.clone()))
}

impl Peek {
    /// The document at `spot`, as it was `found` in the tab, or not read yet.
    pub(super) fn document(
        workspace: &Workspace,
        number: u64,
        (spot, this): (Spot, DatabaseName),
        found: Option<Found>,
    ) -> Option<Self> {
        let from_tab = found.is_some();
        Some(Self {
            over: in_front(workspace)?,
            number,
            shows: Shows::Document(Box::new(Document::known(spot, this, found))),
            from_tab,
        })
    }

    pub(super) fn saved(
        workspace: &Workspace,
        number: u64,
        engine: &Invoker,
        id: &str,
    ) -> Option<Self> {
        let params = saved_queries::IdParams { id: id.to_owned() };
        Some(Self {
            over: in_front(workspace)?,
            number,
            shows: Shows::Saved(Box::new(Saved {
                id: id.to_owned(),
                running: Some(engine.call::<saved_queries::Get>(params)),
                read: Load::Loading,
            })),
            from_tab: false,
        })
    }

    #[must_use]
    pub const fn number(&self) -> u64 {
        self.number
    }

    #[must_use]
    pub const fn shows(&self) -> &Shows {
        &self.shows
    }

    pub(super) fn into_shows(self) -> Shows {
        self.shows
    }

    #[must_use]
    pub const fn is_from_tab(&self) -> bool {
        self.from_tab
    }

    /// The document; none for a saved query.
    #[must_use]
    pub const fn shown_document(&self) -> Option<&Document> {
        match &self.shows {
            Shows::Document(document) => Some(document),
            Shows::Saved(_) => None,
        }
    }

    pub(super) const fn document_mut(&mut self) -> Option<&mut Document> {
        match &mut self.shows {
            Shows::Document(document) => Some(document),
            Shows::Saved(_) => None,
        }
    }

    /// Whether it says what reading the document costs, and waits to be told to.
    #[must_use]
    pub fn asks(&self) -> bool {
        self.shown_document().is_some_and(|document| {
            document.found().is_none() && document.halted().is_none() && !document.is_loading()
        })
    }

    /// Whether the tab that it lies over is still in front, with what it showed.
    pub(super) fn is_over(&self, workspace: &Workspace) -> bool {
        in_front(workspace).as_ref() == Some(&self.over)
    }

    /// The connection of the document leads elsewhere now, to `this`: nothing was read of it there,
    /// which `halted` says. One that waits to be told to read goes on waiting.
    pub(super) fn led_elsewhere(&mut self, this: DatabaseName, halted: Halted) {
        let halted = (!self.asks()).then_some(halted);
        self.from_tab = false;
        if let Some(document) = self.document_mut() {
            *document = document.led_elsewhere(this, halted);
        }
    }

    /// The tab that it lies over, and what that shows.
    pub(super) const fn over(&self) -> &(TabId, Place) {
        &self.over
    }

    /// Reads the document, or reads it again: one read, of `engine`'s tab.
    pub(super) fn read(&mut self, engine: &Reader) {
        if let Shows::Document(document) = &mut self.shows {
            document.read(engine);
        }
    }

    pub(super) fn stop(&mut self) {
        if let Some(document) = self.document_mut() {
            document.stop();
        }
    }

    /// Takes in what was read. Whether a request to the project ended.
    pub(super) fn follow(&mut self) -> bool {
        match &mut self.shows {
            Shows::Document(document) => {
                let over = document.follow();
                self.from_tab &= over != Some(true);
                over.is_some()
            }
            Shows::Saved(saved) => {
                saved.follow();
                false
            }
        }
    }
}

impl Saved {
    fn follow(&mut self) {
        let Some(result) = self.running.as_mut().and_then(ended) else {
            return;
        };
        self.running = None;
        self.read = match result {
            Ok(got) => match read_query(got.text.as_bytes()) {
                Ok(query) => Load::Ready((got.saved, query)),
                Err(_) => Load::Failed(said(tr!(
                    "This version of FireCraft cannot read the query."
                ))),
            },
            Err(error) => Load::Failed(self::failed(&error)),
        };
    }
}

fn failed(error: &firecraft_model::Error) -> ErrorReport {
    report(error, &tr!("The saved query was not read."))
}
