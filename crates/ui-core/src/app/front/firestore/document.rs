//! The tab of one document: its fields, when it was created and changed, and whether it is there
//! (FS-007, FS-027, FS-028).

use std::cell::Cell;
use std::collections::HashSet;

use firecraft_engine::commands::firestore::{GetDocument, GetOutput, GetParams};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::{DatabaseName, DocumentPath, Edition, Timestamp, document_size};

use super::changes::{Known, is_late};
use super::halted::{Halted, Why};
use super::rows;
use super::running::{Reader, Running};
use super::spot::Spot;
use super::versions::Version;
use super::words::{Sought, has_arrived};
use crate::data_views::json_state::JsonViewState;
use crate::data_views::list::touch;
use crate::data_views::rows::DataRow;
use crate::data_views::tree_nodes::NodePath;
use crate::tokens::data::NEAR_LIMIT;
use crate::wire;

/// The sections of a document (FS-027).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Fields,
    Json,
    Metadata,
}

impl Section {
    pub const ALL: [Self; 3] = [Self::Fields, Self::Json, Self::Metadata];

    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Fields => tr!("Fields"),
            Self::Json => tr!("JSON"),
            Self::Metadata => tr!("Metadata"),
        }
    }
}

/// What a read of the document found.
#[derive(Clone)]
pub enum Found {
    Document(DataRow),
    /// No document at the path; there may be documents below it.
    Missing {
        /// It was there before this read.
        gone: bool,
        /// When it was not there last, as far as that is known.
        at: Option<Timestamp>,
    },
}

/// See the module documentation.
pub struct Document {
    spot: Spot,
    this: DatabaseName,
    pub section: Section,
    pub open: HashSet<NodePath>,
    pub json: JsonViewState,
    found: Option<Found>,
    /// Whether the last read was answered.
    brought: bool,
    halted: Option<Halted>,
    running: Option<Running<GetOutput>>,
    /// When it was not there last, as far as that is known.
    gone: Option<Timestamp>,
    /// What became known of it since the read on its way began.
    heard: Known,
    /// The read on its way, or the last one, is a refresh.
    refreshed: bool,
    revision: u64,
    /// Counts how often it was read.
    loads: u64,
    /// Its size, with the revision and the edition that this is of.
    size: Cell<Option<(u64, Edition, Option<Size>)>>,
}

/// Whether it is there, never what it holds (SEC-091).
impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("document"))
            .field(wire!("found"), &self.row().is_some())
            .field(wire!("loading"), &self.running.is_some())
            .finish_non_exhaustive()
    }
}

/// How large a document is, and what its edition allows (FS-028, FS-029).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub bytes: u64,
    pub limit: u64,
}

impl Size {
    /// Whether it is close to the limit or above it: see [`NEAR_LIMIT`].
    #[must_use]
    pub const fn is_near(self) -> bool {
        let [part, whole] = NEAR_LIMIT;
        self.bytes.saturating_mul(whole) >= self.limit.saturating_mul(part)
    }
}

/// The size of the document of `row` at `spot` in a database of `edition`. It takes a look at every
/// value: [`Document::size`] is there for what is drawn.
#[must_use]
pub fn size_of(spot: &Spot, row: &DataRow, edition: Edition) -> Option<Size> {
    let path = DocumentPath::from_text(spot.path()?)?;
    let bytes = document_size(&path, &row.fields);
    touch(usize::try_from(bytes).unwrap_or(usize::MAX));
    Some(Size {
        bytes,
        limit: edition.max_document_bytes(),
    })
}

impl Document {
    pub(super) fn open(engine: &Reader, spot: Spot, this: DatabaseName) -> Self {
        let mut document = Self::known(spot, this, None);
        document.read(engine);
        document
    }

    /// The document as it was `found` before; nothing is read.
    pub(super) fn known(spot: Spot, this: DatabaseName, found: Option<Found>) -> Self {
        let gone = match &found {
            Some(Found::Missing { at, .. }) => *at,
            _ => None,
        };
        Self {
            spot,
            this,
            section: Section::default(),
            open: HashSet::new(),
            json: JsonViewState::default(),
            found,
            brought: false,
            halted: None,
            running: None,
            gone,
            heard: Known::default(),
            refreshed: false,
            revision: 0,
            loads: 0,
            size: Cell::new(None),
        }
    }

    /// The same document where its connection leads now, `this`, of which nothing was read:
    /// `halted` says why.
    pub(super) fn led_elsewhere(&self, this: DatabaseName, halted: Option<Halted>) -> Self {
        Self {
            section: self.section,
            halted,
            revision: self.revision.wrapping_add(1),
            loads: self.loads.wrapping_add(1),
            ..Self::known(self.spot.clone(), this, None)
        }
    }

    /// Whether there is no document at the path, as far as is known.
    pub(super) const fn is_missing(&self) -> bool {
        matches!(self.found, Some(Found::Missing { .. }))
    }

    /// Whether the last read was a refresh.
    pub(super) const fn was_refreshed(&self) -> bool {
        self.refreshed
    }

    /// Reads it again because the user asked for it.
    pub(super) fn refresh(&mut self, engine: &Reader) {
        self.read(engine);
        self.refreshed = true;
    }

    /// Reads it, or reads it again: one read.
    pub(super) fn read(&mut self, engine: &Reader) {
        self.brought = false;
        self.halted = None;
        self.refreshed = false;
        self.heard = Known::default();
        self.running = Some(engine.call::<GetDocument>(GetParams {
            connection: self.spot.connection.clone(),
            database: Some(self.spot.database.clone()),
            path: self.spot.path().unwrap_or_default().to_owned(),
        }));
    }

    pub(super) fn stop(&mut self) {
        if self.running.take().is_some() {
            self.halted = Some(Halted::stopped(self.not_read()));
        }
    }

    /// What a read that brought nothing leaves.
    fn not_read(&self) -> String {
        if self.found.is_none() {
            tr!("The document was not read.")
        } else {
            tr!("The document was not refreshed: what is shown is from before.")
        }
    }

    pub(super) fn follow(&mut self) -> Option<bool> {
        let result = self.running.as_mut()?.ended()?;
        self.running = None;
        let read = result.is_ok();
        self.take(result);
        Some(read)
    }

    fn take(&mut self, result: Result<GetOutput, Error>) {
        let output = match result {
            Ok(output) => output,
            Err(error) => {
                self.brought = has_arrived(&error);
                let what = self.not_read();
                self.halted = Some(Halted::refused(&error, &what, Sought::Document));
                return;
            }
        };
        self.brought = true;
        self.revision = self.revision.wrapping_add(1);
        self.loads = self.loads.wrapping_add(1);
        let missed = output.gone_at.as_deref().map(Timestamp::parse_rfc3339);
        let missed = missed.and_then(Result::ok);
        let read = output
            .document
            .map(|json| rows::document(&json.to_string(), &self.this));
        let read = read.map(|read| read.map(|document| rows::row(document, false, None)));
        // It is compared with what became known since it was asked for, and with nothing from
        // before: the clock of an emulator can have been set back.
        let heard = std::mem::take(&mut self.heard);
        let is_older = match &read {
            Some(Some(row)) => rows::changed_at(row)
                .is_some_and(|at| heard.written > Some(at) || heard.gone >= Some(at)),
            Some(None) => false,
            None => heard.written.is_some() && (missed.is_none() || heard.written > missed),
        };
        if is_older {
            return;
        }
        self.gone = missed.max(heard.gone);
        match read {
            None => {
                let gone = matches!(
                    self.found,
                    Some(Found::Document(_) | Found::Missing { gone: true, .. })
                );
                let at = self.gone;
                self.found = Some(Found::Missing { gone, at });
                // Nothing of what it held stays.
                self.json = JsonViewState {
                    form: self.json.form,
                    ..JsonViewState::default()
                };
                self.open.clear();
            }
            Some(row) => match row {
                Some(row) => self.found = Some(Found::Document(row)),
                None => {
                    self.halted = Some(Halted {
                        why: Why::Refused,
                        report: crate::app::view::said(tr!(
                            "The document arrived in a form this version cannot read."
                        )),
                        said: None,
                        link: None,
                        index: None,
                    });
                }
            },
        }
    }

    /// It is `now`, or was not there at `gone`: FireCraft changed it, or read it for another view.
    /// A read that is on its way may be of before or after that, which shows once it ends.
    pub(super) fn landed(
        &mut self,
        path: &DocumentPath,
        now: Option<&Version>,
        gone: Option<Timestamp>,
    ) {
        let known = Known {
            gone: self.gone,
            ..Known::of(self.row())
        };
        if is_late(known, now, gone) {
            return;
        }
        let gone = gone.filter(|_| now.is_none());
        self.heard = self.heard.and(Known {
            written: now.map(|now| now.updated),
            gone,
        });
        self.gone = gone.max(self.gone);
        self.halted = None;
        self.revision = self.revision.wrapping_add(1);
        match now {
            Some(now) => self.found = Some(Found::Document(now.row(path, false, None, None))),
            None => {
                self.found = Some(Found::Missing {
                    gone: true,
                    at: self.gone,
                });
                self.json = JsonViewState {
                    form: self.json.form,
                    ..JsonViewState::default()
                };
                self.open.clear();
            }
        }
    }

    #[must_use]
    pub const fn spot(&self) -> &Spot {
        &self.spot
    }

    #[must_use]
    pub const fn this(&self) -> &DatabaseName {
        &self.this
    }

    #[must_use]
    pub const fn found(&self) -> Option<&Found> {
        self.found.as_ref()
    }

    /// The document, when it is there.
    #[must_use]
    pub const fn row(&self) -> Option<&DataRow> {
        match &self.found {
            Some(Found::Document(row)) => Some(row),
            _ => None,
        }
    }

    /// The size of the document as it is shown, in a database of `edition`: worked out once for
    /// each revision, and not with every frame.
    #[must_use]
    pub fn size(&self, edition: Edition) -> Option<Size> {
        let of = (self.revision, edition);
        if let Some((revision, edition, size)) = self.size.get()
            && (revision, edition) == of
        {
            return size;
        }
        let size = self.row().and_then(|row| size_of(&self.spot, row, edition));
        self.size.set(Some((of.0, of.1, size)));
        size
    }

    #[must_use]
    pub const fn halted(&self) -> Option<&Halted> {
        self.halted.as_ref()
    }

    /// Whether the last read was refused or stopped.
    #[must_use]
    pub const fn brought_nothing(&self) -> bool {
        self.running.is_none() && self.halted.is_some() && !self.brought
    }

    #[must_use]
    pub const fn is_loading(&self) -> bool {
        self.running.is_some()
    }

    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Which reading of it is shown: another after a refresh, with which the selection ends
    /// (UX-207), and the same after a change that FireCraft made.
    #[must_use]
    pub const fn loads(&self) -> u64 {
        self.loads
    }
}
