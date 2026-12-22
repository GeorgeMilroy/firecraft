//! The tab of one document: its fields, when it was created and changed, and whether it is there
//! (FS-007, FS-027, FS-028).

use std::collections::HashSet;

use firecraft_engine::Invoker;
use firecraft_engine::commands::firestore::{GetDocument, GetOutput, GetParams};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::{DatabaseName, DocumentPath, Edition, document_size};

use super::rows;
use super::running::Running;
use super::spot::Spot;
use super::words::{GET_PERMISSION, refusal};
use crate::app::view::ErrorReport;
use crate::data_views::json_state::JsonViewState;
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
pub enum Found {
    Document(DataRow),
    /// No document at the path; there may be documents below it.
    Missing {
        /// It was there before this read.
        gone: bool,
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
    failed: Option<ErrorReport>,
    running: Option<Running<GetOutput>>,
    revision: u64,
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

/// The size of the document of `row` at `spot` in a database of `edition`.
#[must_use]
pub fn size_of(spot: &Spot, row: &DataRow, edition: Edition) -> Option<Size> {
    let path = DocumentPath::from_text(spot.path()?)?;
    Some(Size {
        bytes: document_size(&path, &row.fields),
        limit: edition.max_document_bytes(),
    })
}

impl Document {
    pub(super) fn open(engine: &Invoker, spot: Spot, this: DatabaseName) -> Self {
        let mut document = Self {
            spot,
            this,
            section: Section::default(),
            open: HashSet::new(),
            json: JsonViewState::default(),
            found: None,
            failed: None,
            running: None,
            revision: 0,
        };
        document.read(engine);
        document
    }

    /// Reads it, or reads it again: one read.
    pub(super) fn read(&mut self, engine: &Invoker) {
        self.failed = None;
        self.running = Some(Running::new(engine.call::<GetDocument>(GetParams {
            connection: self.spot.connection.clone(),
            database: Some(self.spot.database.clone()),
            path: self.spot.path().unwrap_or_default().to_owned(),
        })));
    }

    pub(super) fn stop(&mut self) {
        if self.running.take().is_some() && self.found.is_none() {
            self.failed = Some(crate::app::view::said(tr!("Reading was stopped.")));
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
                let what = tr!("The document was not read.");
                self.failed = Some(refusal(&error, &what, GET_PERMISSION));
                return;
            }
        };
        self.revision = self.revision.wrapping_add(1);
        match output.document {
            None => {
                let gone = matches!(
                    self.found,
                    Some(Found::Document(_) | Found::Missing { gone: true })
                );
                self.found = Some(Found::Missing { gone });
            }
            Some(json) => match rows::document(&json.to_string(), &self.this) {
                Some(document) => self.found = Some(Found::Document(rows::row(document))),
                None => {
                    self.failed = Some(crate::app::view::said(tr!(
                        "The document arrived in a form this version cannot read."
                    )));
                }
            },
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

    #[must_use]
    pub const fn failed(&self) -> Option<&ErrorReport> {
        self.failed.as_ref()
    }

    #[must_use]
    pub const fn is_loading(&self) -> bool {
        self.running.is_some()
    }

    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }
}
