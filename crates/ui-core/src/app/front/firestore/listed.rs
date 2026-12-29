//! The collections of a database or a document, or the documents of a collection, read a page at
//! a time (FS-005, FS-006): what the navigator, the tab of a database and the subcollections of
//! a document show. Only paths are kept.

use std::collections::HashMap;

use firecraft_engine::commands::firestore::{
    CollectionsOutput, CollectionsParams, DocumentsListOutput, DocumentsListParams,
    ListCollections, ListDocuments, ListedEntry,
};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::Timestamp;

use super::changes::{Known, Missed, is_late};
use super::halted::Halted;
use super::running::{LargeRead, Reader, Running};
use super::spot::{Spot, SpotKind};
use super::versions::Version;
use super::words::{Sought, has_arrived};
use crate::app::workspace::model::TabId;
use crate::tokens::data::REMEMBERED_CHANGES;
use crate::wire;

/// One thing a listing named.
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    pub spot: Spot,
    /// A path with no document but documents below it (FS-008).
    pub missing: bool,
    /// When the version of the document was written that is known last.
    written: Option<Timestamp>,
}

enum Reading {
    Collections(Running<CollectionsOutput>),
    Documents(Running<DocumentsListOutput>),
}

/// What was listed together, from a first page on.
#[derive(Default)]
struct Pages {
    entries: Vec<Entry>,
    count: usize,
    next: Option<String>,
    /// How many documents arrived that this version cannot read (SEC-061).
    unread: u64,
    confirmed: Option<LargeRead>,
    missed: Missed<Spot>,
}

impl Pages {
    fn loaded(&self) -> u64 {
        let entries = u64::try_from(self.entries.len()).unwrap_or(u64::MAX);
        entries.saturating_add(self.unread)
    }
}

/// See the module documentation.
pub struct Listed {
    parent: Spot,
    shown: Pages,
    read: bool,
    /// A listing from a new first page, until as many pages are there as are shown.
    coming: Option<Pages>,
    /// What was told of documents since the listing was asked for that is on its way, which can be
    /// from before that.
    heard: HashMap<Spot, Known>,
    running: Option<Reading>,
    /// The tab that asked last; none for the navigator, whose requests are no tab's (PRD-050).
    pub(super) asked_by: Option<TabId>,
    /// Whether a page arrived since the last listing from a first page began.
    brought: bool,
    halted: Option<Halted>,
    /// The last refresh that brought nothing, until one succeeds.
    not_refreshed: Option<Halted>,
    asks: Option<LargeRead>,
    /// The last request was for the next page.
    wants_more: bool,
    /// A listing from a first page has ended and its collections were not counted since (FS-202).
    uncounted: bool,
}

impl Listed {
    pub(super) fn new(parent: Spot) -> Self {
        Self {
            parent,
            shown: Pages::default(),
            read: false,
            coming: None,
            heard: HashMap::new(),
            running: None,
            asked_by: None,
            brought: false,
            halted: None,
            not_refreshed: None,
            asks: None,
            wants_more: false,
            uncounted: false,
        }
    }

    /// The same place where its connection leads now, of which nothing was listed: `halted` says
    /// why.
    pub(super) fn led_elsewhere(&self, halted: Halted) -> Self {
        Self {
            halted: Some(halted),
            ..Self::new(self.parent.clone())
        }
    }

    /// Lists from a new first page, as many pages as are there. What is shown stays until they
    /// have come (FS-012).
    pub(super) fn refresh(&mut self, engine: &Reader) {
        self.wants_more = false;
        self.heard.clear();
        self.brought = false;
        self.coming = Some(Pages {
            missed: self.shown.missed.clone(),
            ..Pages::default()
        });
        self.send(engine);
    }

    /// Reads the next page.
    pub(super) fn more(&mut self, engine: &Reader) {
        if self.running.is_none() && self.shown.next.is_some() {
            self.wants_more = true;
            self.heard.clear();
            self.coming = None;
            self.send(engine);
        }
    }

    /// Asks once more for what a listing that was refused, stopped or not agreed to was for.
    pub(super) fn again(&mut self, engine: &Reader) {
        if self.running.is_some() {
            return;
        }
        if self.wants_more {
            self.more(engine);
        } else {
            self.refresh(engine);
        }
    }

    pub(super) fn answer(&mut self, engine: &Reader, go_on: bool) {
        let Some(asks) = self.asks.take() else {
            return;
        };
        if go_on {
            self.reading_mut().confirmed = Some(asks);
            self.send(engine);
        } else {
            self.halt(Halted::declined);
        }
    }

    /// Whether it was listed from a first page on since this was last asked.
    pub(super) const fn take_uncounted(&mut self) -> bool {
        std::mem::replace(&mut self.uncounted, false)
    }

    fn reading(&self) -> &Pages {
        self.coming.as_ref().unwrap_or(&self.shown)
    }

    fn reading_mut(&mut self) -> &mut Pages {
        self.coming.as_mut().unwrap_or(&mut self.shown)
    }

    fn send(&mut self, engine: &Reader) {
        self.halted = None;
        self.asks = None;
        let engine = engine.below(&self.parent);
        let connection = self.parent.connection.clone();
        let database = Some(self.parent.database.clone());
        let page_token = self.reading().next.clone();
        let path = self.parent.path().map(str::to_owned);
        self.running = Some(if self.parent.kind() == SpotKind::Collection {
            let params = DocumentsListParams {
                connection,
                database,
                collection: path.unwrap_or_default(),
                page_size: None,
                page_token,
                show_missing: false,
                loaded: self.reading().loaded(),
            };
            let confirmed = self.reading().confirmed;
            Reading::Documents(engine.call_confirming::<ListDocuments>(params, confirmed))
        } else {
            Reading::Collections(engine.call::<ListCollections>(CollectionsParams {
                connection,
                database,
                parent: path,
                page_token,
            }))
        });
    }

    /// Takes in a page that has ended. Whether it was read, once.
    pub(super) fn follow(&mut self, engine: &Reader) -> Option<bool> {
        let result = match self.running.as_mut()? {
            Reading::Collections(running) => running.ended()?.map(|output| {
                let found = output.collections.iter();
                let entries = found.map(|path| self.entry(path, false, None)).collect();
                (entries, output.next_page_token, 0)
            }),
            Reading::Documents(running) => running.ended()?.map(|output| {
                let arrived = output.entries.len();
                let entries = output.entries.iter().filter_map(|entry| match entry {
                    ListedEntry::Found(document) => {
                        let path = document.get(wire!("path"))?.as_str()?;
                        Some(self.entry(path, false, entry.update_time()))
                    }
                    ListedEntry::Missing(path) => Some(self.entry(path, true, None)),
                });
                let entries: Vec<Entry> = entries.collect();
                let lost = u64::try_from(arrived.saturating_sub(entries.len()));
                let unread = output.unread.saturating_add(lost.unwrap_or(u64::MAX));
                (entries, output.next_page_token, unread)
            }),
        };
        self.running = None;
        Some(self.take(engine, result))
    }

    fn entry(&self, path: &str, missing: bool, written: Option<Timestamp>) -> Entry {
        Entry {
            spot: self.parent.at(path),
            missing,
            written,
        }
    }

    fn take(
        &mut self,
        engine: &Reader,
        result: Result<(Vec<Entry>, Option<String>, u64), Error>,
    ) -> bool {
        let (entries, next, unread) = match result {
            Ok(page) => page,
            Err(error) => {
                self.brought |= has_arrived(&error);
                // Agreeing to a refresh agrees to as many as are there.
                let aim = match &self.coming {
                    Some(_) if self.shown.count > 1 => self.shown.loaded(),
                    _ => 0,
                };
                self.asks = LargeRead::of(&error, self.reading().loaded(), aim);
                if self.asks.is_none() {
                    self.halt(|what| Halted::refused(&error, &what, Sought::Listing));
                }
                return false;
            }
        };
        self.brought = true;
        let wanted = self.shown.count;
        let reading = self.reading_mut();
        reading.entries.extend(entries);
        reading.next = next;
        reading.unread = reading.unread.saturating_add(unread);
        reading.count = reading.count.saturating_add(1);
        let whole = reading.count >= wanted || reading.next.is_none();
        if self.coming.is_some() && !whole {
            self.send(engine);
        } else {
            if let Some(whole) = self.coming.take() {
                self.shown = whole;
                self.uncounted = true;
                self.not_refreshed = None;
            }
            self.read = true;
            self.catch_up();
        }
        true
    }

    /// The listing that has come can be from before what was told while it was on its way.
    fn catch_up(&mut self) {
        let heard = std::mem::take(&mut self.heard);
        let missed = &self.shown.missed;
        self.shown.entries.retain(|entry| {
            if entry.written.is_some() {
                return entry.written > missed.known(&entry.spot).gone;
            }
            // Without its time, only what was told since it was asked for says that it is gone.
            let told = heard.get(&entry.spot).copied().unwrap_or_default();
            entry.missing || told.gone.is_none() || told.written > told.gone
        });
        for (spot, known) in heard {
            if known.written > known.gone {
                self.stands(&spot, known.written);
            }
        }
    }

    /// The document at `spot` is `now`, or was not there at `gone`: nothing is listed again for it.
    pub(super) fn landed(&mut self, spot: &Spot, now: Option<&Version>, gone: Option<Timestamp>) {
        let there = now.is_some();
        let at = self
            .shown
            .entries
            .iter()
            .position(|entry| entry.spot == *spot);
        let held = Known {
            written: at.and_then(|at| self.shown.entries.get(at)?.written),
            gone: None,
        };
        // It is said late: it was found gone since, or was written since.
        if is_late(held.and(self.shown.missed.known(spot)), now, gone) {
            return;
        }
        // It is one of these, or in one of these collections.
        let trail = spot.trail();
        let mut above = trail.iter().rev().skip(1);
        let is_here = above.next() == Some(&self.parent) || above.next() == Some(&self.parent);
        let written = now.map(|now| now.updated);
        let on_its_way = self.coming.is_some() || self.running.is_some();
        let room = self.heard.len() < REMEMBERED_CHANGES || self.heard.contains_key(spot);
        if is_here && on_its_way && room {
            let told = self.heard.entry(spot.clone()).or_default();
            *told = told.and(Known { written, gone });
        }
        if is_here && !there {
            for pages in [Some(&mut self.shown), self.coming.as_mut()]
                .into_iter()
                .flatten()
            {
                pages.missed.note(spot.clone(), gone);
            }
        }
        if !self.read {
            return;
        }
        if there {
            self.stands(spot, written);
        } else if let Some(at) = at {
            self.shown.entries.remove(at);
        }
    }

    /// There is a document at `spot`, of which this version is known. A collection is there as soon
    /// as it holds one; whether it is gone with its last is not known.
    fn stands(&mut self, spot: &Spot, written: Option<Timestamp>) {
        let trail = spot.trail();
        let mut above = trail.iter().rev().skip(1);
        if self.parent.kind() != SpotKind::Collection {
            if let (Some(holds), Some(parent)) = (above.next(), above.next())
                && *parent == self.parent
            {
                self.show(holds, None);
            }
            return;
        }
        let mut entries = self.shown.entries.iter_mut();
        if let Some(entry) = entries.find(|entry| entry.spot == *spot) {
            entry.missing = false;
            entry.written = entry.written.max(written);
        } else if above.next() == Some(&self.parent) {
            self.show(spot, written);
        }
    }

    /// Lists `spot` at its place among the others, unless it is there or may come with a later page.
    fn show(&mut self, spot: &Spot, written: Option<Timestamp>) {
        let entries = &mut self.shown.entries;
        if entries.iter().any(|entry| entry.spot == *spot) {
            return;
        }
        let id = spot.id().as_bytes();
        let after = entries.iter().position(|it| it.spot.id().as_bytes() > id);
        if after.is_none() && self.shown.next.is_some() {
            return;
        }
        let entry = Entry {
            spot: spot.clone(),
            missing: false,
            written,
        };
        entries.insert(after.unwrap_or(entries.len()), entry);
    }

    /// Stops the page on its way.
    pub(super) fn stop(&mut self) {
        if self.running.take().is_some() {
            self.halt(Halted::stopped);
        }
    }

    /// Ends a reading that brought nothing: what is shown stays.
    fn halt(&mut self, how: impl FnOnce(String) -> Halted) {
        let documents = self.parent.kind() == SpotKind::Collection;
        let anew = self.coming.take().is_some();
        let what = match (self.read, anew) {
            (false, _) if documents => tr!("The documents were not listed."),
            (false, _) => tr!("The collections were not listed."),
            (true, true) => tr!("The list was not refreshed: what is shown is from before."),
            (true, false) => tr!("The next page was not listed."),
        };
        if self.read && anew {
            self.not_refreshed = Some(how(what));
        } else {
            self.halted = Some(how(what));
        }
    }

    /// In the order the server gave them.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.shown.entries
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

    /// Why what is shown is from before a refresh: until one has succeeded, whatever else was
    /// read since (FS-012).
    #[must_use]
    pub const fn not_refreshed(&self) -> Option<&Halted> {
        self.not_refreshed.as_ref()
    }

    #[must_use]
    pub const fn halted(&self) -> Option<&Halted> {
        self.halted.as_ref()
    }

    /// Whether the last listing from a first page was refused or stopped before anything arrived.
    #[must_use]
    pub const fn brought_nothing(&self) -> bool {
        let ended = self.halted.is_some() || self.not_refreshed.is_some();
        self.running.is_none() && ended && !self.brought
    }

    /// How many documents arrived that this version cannot read.
    #[must_use]
    pub const fn unread(&self) -> u64 {
        self.shown.unread
    }

    /// Whether the server has more: exactly while it gave a token (FS-009).
    #[must_use]
    pub const fn more_exist(&self) -> bool {
        self.shown.next.is_some()
    }

    /// Whether the next page is offered apart from trying again, which may be for the same page.
    #[must_use]
    pub const fn offers_more(&self) -> bool {
        self.more_exist() && !(self.halted.is_some() && self.wants_more)
    }

    pub(super) const fn asks(&self) -> Option<LargeRead> {
        self.asks
    }
}

/// Counts only (SEC-091).
impl std::fmt::Debug for Listed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("listed"))
            .field(wire!("entries"), &self.shown.entries.len())
            .field(wire!("unread"), &self.shown.unread)
            .field(wire!("more"), &self.shown.next.is_some())
            .field(wire!("loading"), &self.running.is_some())
            .finish_non_exhaustive()
    }
}
