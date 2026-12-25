//! The databases of a connection as last listed in this session (FS-001, FS-004, FS-173).

use firecraft_engine::commands::firestore::{
    DatabasesOutput, DatabasesParams, ListDatabases, Listing,
};
use firecraft_engine::firestore::databases::DatabaseView;
use firecraft_i18n::tr;
use firecraft_model::UtcTime;

use super::running::{Reader, Running};
use super::words::{Sought, default_id, refusal};
use crate::app::view::ErrorReport;
use crate::wire;

/// See the module documentation.
#[derive(Default)]
pub struct Databases {
    running: Option<Running<DatabasesOutput>>,
    last: Option<DatabasesOutput>,
    failed: Option<(ErrorReport, UtcTime)>,
}

/// Counts only (SEC-091).
impl std::fmt::Debug for Databases {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("databases"))
            .field(wire!("listed"), &self.all().len())
            .field(wire!("loading"), &self.running.is_some())
            .finish_non_exhaustive()
    }
}

impl Databases {
    pub(super) fn list(&mut self, engine: &Reader, connection: &str) {
        self.failed = None;
        self.running = Some(engine.call::<ListDatabases>(DatabasesParams {
            connection: connection.to_owned(),
        }));
    }

    pub(super) fn follow(&mut self, now: UtcTime) -> Option<bool> {
        let result = self.running.as_mut()?.ended()?;
        self.running = None;
        let listed = result.is_ok();
        match result {
            Ok(output) => self.last = Some(output),
            Err(error) => {
                let what = tr!("The databases were not listed.");
                self.failed = Some((refusal(&error, &what, Sought::Databases), now));
            }
        }
        Some(listed)
    }

    /// A database typed by hand answered and was saved with the connection.
    pub(super) fn added(&mut self, id: &str) {
        if let Some(last) = &mut self.last
            && !last.databases.iter().any(|known| known.id == id)
        {
            last.databases
                .push(DatabaseView::not_known(id, true, false));
        }
    }

    /// The user took a database off the list: it stays when the listing names it as well, or when
    /// it is the one every project may have.
    pub(super) fn taken_off(&mut self, id: &str) {
        if let Some(last) = &mut self.last {
            last.databases
                .retain(|known| known.id != id || known.listed || id == default_id());
            let known = last.databases.iter_mut().filter(|known| known.id == id);
            known.for_each(|known| known.added_by_hand = false);
        }
    }

    /// The project was listed and has no database: the address of the console's page for them,
    /// where there is one (CON-115).
    #[must_use]
    pub fn none_there(&self) -> Option<Option<&str>> {
        let last = self.last.as_ref().filter(|last| last.none_listed)?;
        Some(last.console_address.as_deref())
    }

    #[must_use]
    pub fn all(&self) -> &[DatabaseView] {
        self.last.as_ref().map_or(&[], |last| &last.databases)
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&DatabaseView> {
        self.all().iter().find(|database| database.id == id)
    }

    #[must_use]
    pub const fn is_loading(&self) -> bool {
        self.running.is_some()
    }

    /// Whether a listing was ever asked for.
    #[must_use]
    pub const fn is_asked(&self) -> bool {
        self.running.is_some() || self.last.is_some() || self.failed.is_some()
    }

    /// Why nothing was listed, and when.
    #[must_use]
    pub const fn failed(&self) -> Option<&(ErrorReport, UtcTime)> {
        self.failed.as_ref()
    }

    /// What the last listing says beside its databases: that it was refused, or that nothing is
    /// there.
    #[must_use]
    pub fn note(&self) -> Option<String> {
        let last = self.last.as_ref()?;
        Some(match (&last.listing, &last.refused) {
            (Listing::Refused, Some(refused)) => match (&refused.permission, &refused.api) {
                (Some(permission), _) => tr!(
                    "Listing the databases was refused: the permission {permission} is missing. \
                     A database whose ID you know can still be opened.",
                    permission = permission.shown.as_str()
                ),
                (None, Some(api)) => tr!(
                    "Listing the databases was refused: the API {api} is not enabled in the \
                     project.",
                    api = api.shown.as_str()
                ),
                (None, None) => tr!(
                    "Listing the databases was refused (code {code}). A database whose ID you \
                     know can still be opened.",
                    code = refused.code
                ),
            },
            (Listing::NotServedByEmulator, _) => tr!(
                "The emulator does not list its databases, and makes one for any ID it is sent: \
                 a mistyped ID opens an empty database."
            ),
            _ if last.none_listed => tr!("The project has no Firestore database yet."),
            _ => return None,
        })
    }

    /// Whether the last listing was refused.
    #[must_use]
    pub fn is_refused(&self) -> bool {
        self.last
            .as_ref()
            .is_some_and(|last| matches!(last.listing, Listing::Refused))
    }
}
