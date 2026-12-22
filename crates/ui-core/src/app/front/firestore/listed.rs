//! The collections of a database or a document, or the documents of a collection, read a page at
//! a time (FS-005, FS-006): what the navigator, the tab of a database and the subcollections of
//! a document show. Only paths are kept.

use firecraft_engine::Invoker;
use firecraft_engine::commands::firestore::{
    CollectionsOutput, CollectionsParams, DocumentsListOutput, DocumentsListParams,
    ListCollections, ListDocuments, ListedEntry,
};
use firecraft_i18n::tr;
use firecraft_model::Error;

use super::running::{LargeRead, Running};
use super::spot::{Spot, SpotKind};
use super::words::{LIST_PERMISSION, refusal};
use crate::app::view::ErrorReport;
use crate::wire;

/// One thing a listing named.
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    pub spot: Spot,
    /// A path with no document but documents below it (FS-008).
    pub missing: bool,
}

enum Reading {
    Collections(Running<CollectionsOutput>),
    Documents(Running<DocumentsListOutput>),
}

/// See the module documentation.
pub struct Listed {
    parent: Spot,
    entries: Vec<Entry>,
    next: Option<String>,
    running: Option<Reading>,
    /// The page on its way starts the list anew.
    anew: bool,
    read: bool,
    failed: Option<ErrorReport>,
    asks: Option<LargeRead>,
    confirmed: Option<LargeRead>,
}

impl Listed {
    /// The first page below `parent`, asked for.
    pub(super) fn start(engine: &Invoker, parent: Spot) -> Self {
        let mut listed = Self {
            parent,
            entries: Vec::new(),
            next: None,
            running: None,
            anew: true,
            read: false,
            failed: None,
            asks: None,
            confirmed: None,
        };
        listed.send(engine);
        listed
    }

    /// Reads again from the first page; what is shown stays until it is there.
    pub(super) fn refresh(&mut self, engine: &Invoker) {
        self.anew = true;
        self.confirmed = None;
        self.send(engine);
    }

    /// Reads the next page, or the one that failed.
    pub(super) fn more(&mut self, engine: &Invoker) {
        if self.running.is_none() && (self.anew || self.next.is_some()) {
            self.send(engine);
        }
    }

    pub(super) fn answer(&mut self, engine: &Invoker, go_on: bool) {
        if let Some(asks) = self.asks.take()
            && go_on
        {
            self.confirmed = Some(asks);
            self.send(engine);
        }
    }

    fn loaded(&self) -> u64 {
        if self.anew {
            0
        } else {
            u64::try_from(self.entries.len()).unwrap_or(u64::MAX)
        }
    }

    fn send(&mut self, engine: &Invoker) {
        self.failed = None;
        self.asks = None;
        let connection = self.parent.connection.clone();
        let database = Some(self.parent.database.clone());
        let page_token = self.next.clone().filter(|_| !self.anew);
        let path = self.parent.path().map(str::to_owned);
        self.running = Some(if self.parent.kind() == SpotKind::Collection {
            let params = DocumentsListParams {
                connection,
                database,
                collection: path.unwrap_or_default(),
                page_size: None,
                page_token,
                show_missing: false,
                loaded: self.loaded(),
            };
            let given: Vec<String> = self.confirmed.iter().map(|read| read.text()).collect();
            Reading::Documents(Running::new(
                engine.call_confirming::<ListDocuments>(params, given),
            ))
        } else {
            Reading::Collections(Running::new(engine.call::<ListCollections>(
                CollectionsParams {
                    connection,
                    database,
                    parent: path,
                    page_token,
                },
            )))
        });
    }

    /// Takes in a page that has ended. Whether it was read, once.
    pub(super) fn follow(&mut self) -> Option<bool> {
        let result = match self.running.as_mut()? {
            Reading::Collections(running) => running.ended()?.map(|output| {
                let found = output.collections.iter();
                let entries = found.map(|path| self.entry(path, false)).collect();
                (entries, output.next_page_token)
            }),
            Reading::Documents(running) => running.ended()?.map(|output| {
                let entries = output.entries.iter().filter_map(|entry| match entry {
                    ListedEntry::Found(document) => {
                        let path = document.get(wire!("path"))?.as_str()?;
                        Some(self.entry(path, false))
                    }
                    ListedEntry::Missing(path) => Some(self.entry(path, true)),
                });
                (entries.collect(), output.next_page_token)
            }),
        };
        self.running = None;
        Some(self.take(result))
    }

    fn entry(&self, path: &str, missing: bool) -> Entry {
        Entry {
            spot: self.parent.at(path),
            missing,
        }
    }

    fn take(&mut self, result: Result<(Vec<Entry>, Option<String>), Error>) -> bool {
        match result {
            Ok((entries, next)) => {
                if self.anew {
                    self.entries.clear();
                }
                self.entries.extend(entries);
                self.next = next;
                self.anew = false;
                self.read = true;
                true
            }
            Err(error) => {
                self.asks = LargeRead::of(&error, self.loaded(), 0);
                if self.asks.is_none() {
                    let what = if self.parent.kind() == SpotKind::Collection {
                        tr!("The documents were not listed.")
                    } else {
                        tr!("The collections were not listed.")
                    };
                    self.failed = Some(refusal(&error, &what, LIST_PERMISSION));
                }
                false
            }
        }
    }

    /// Stops the page on its way.
    pub(super) fn stop(&mut self) {
        self.running = None;
    }

    /// In the order the server gave them.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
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
    pub const fn failed(&self) -> Option<&ErrorReport> {
        self.failed.as_ref()
    }

    /// Whether the server has more: exactly while it gave a token (FS-009).
    #[must_use]
    pub const fn more_exist(&self) -> bool {
        self.next.is_some()
    }

    pub(super) const fn asks(&self) -> Option<LargeRead> {
        self.asks
    }
}

/// Counts only (SEC-091).
impl std::fmt::Debug for Listed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("listed"))
            .field(wire!("entries"), &self.entries.len())
            .field(wire!("more"), &self.next.is_some())
            .field(wire!("loading"), &self.running.is_some())
            .finish_non_exhaustive()
    }
}
