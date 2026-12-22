//! The state of a data view as commands take and give it (UX-213, UX-024): what a saved view, a
//! remembered layout and a restored tab hold. The interface owns the forms inside; the engine
//! bounds their size and keeps them as given.

use std::fmt;

use firecraft_model::{Category, Error, ErrorCode, error_code, text};
use firecraft_store::workspace::{self, ViewState as Stored};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The most bytes the texts of one view state hold together: room for the layout of a few
/// hundred columns.
pub const MAX_VIEW_BYTES: usize = 65_536;

/// The code of a view state, or of the values of its filter, longer than [`MAX_VIEW_BYTES`];
/// the fact `limit` is that bound.
pub const VIEW_TOO_LARGE: ErrorCode = error_code!("data_views.state_too_large");

/// A service of a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    /// Firestore.
    Firestore,
    /// Cloud Storage.
    Storage,
    /// The Realtime Database.
    Database,
}

impl From<Service> for workspace::Service {
    fn from(service: Service) -> Self {
        match service {
            Service::Firestore => Self::Firestore,
            Service::Storage => Self::Storage,
            Service::Database => Self::Database,
        }
    }
}

impl From<workspace::Service> for Service {
    fn from(service: workspace::Service) -> Self {
        match service {
            workspace::Service::Firestore => Self::Firestore,
            workspace::Service::Storage => Self::Storage,
            workspace::Service::Database => Self::Database,
        }
    }
}

/// The state of a data view. Each member but the kind is JSON text in the interface's own form,
/// given back exactly as it was given.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ViewState {
    /// The view kind (UX-200): table, tree or JSON.
    pub view_kind: String,
    /// The columns: order, width, visibility, pinning and splitting (UX-101, UX-106).
    pub columns: String,
    /// The sort.
    pub sort: String,
    /// The local filter without its values; absent without one.
    #[serde(default)]
    pub filter: Option<String>,
    /// The preview mode of collapsed records (UX-209).
    pub preview: String,
}

/// A filter and columns name fields of remote data (SEC-091).
impl fmt::Debug for ViewState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ViewState")
            .field("filter", &self.filter.is_some())
            .finish_non_exhaustive()
    }
}

impl ViewState {
    /// The state as the store keeps it.
    ///
    /// # Errors
    ///
    /// [`VIEW_TOO_LARGE`].
    pub(crate) fn into_stored(self) -> Result<Stored, Error> {
        let size = [&self.view_kind, &self.columns, &self.sort, &self.preview]
            .into_iter()
            .chain(self.filter.as_ref())
            .fold(0_usize, |size, text| size.saturating_add(text.len()));
        bounded(size)?;
        Ok(Stored {
            view_kind: self.view_kind,
            columns: self.columns,
            sort: self.sort,
            filter: self.filter,
            preview: self.preview,
        })
    }
}

/// Refuses a text of `size` bytes above [`MAX_VIEW_BYTES`].
pub(crate) fn bounded(size: usize) -> Result<(), Error> {
    if size > MAX_VIEW_BYTES {
        return Err(Error::new(Category::InvalidInput, VIEW_TOO_LARGE)
            .with_fact(text!("limit"), MAX_VIEW_BYTES));
    }
    Ok(())
}

impl From<Stored> for ViewState {
    fn from(state: Stored) -> Self {
        Self {
            view_kind: state.view_kind,
            columns: state.columns,
            sort: state.sort,
            filter: state.filter,
            preview: state.preview,
        }
    }
}
