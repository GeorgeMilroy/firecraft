//! The built-in commands, and the registry that holds them all.
//!
//! Every ID registered here is allocated in `registries/commands.txt` (QA-022); a test compares
//! the two. The file is append-only, so a command that is withdrawn (ARC-031) keeps its line and
//! is listed in [`WITHDRAWN`] instead.

pub mod activity;
mod app_info;
pub mod connections;
pub mod data;
pub mod data_views;
pub mod firestore;
pub mod firestore_queries;
pub mod firestore_writes;
pub mod gcloud;
pub mod google;
pub mod known_names;
#[cfg(any(test, feature = "testkit"))]
pub mod probe;
pub mod projects;
pub mod query_files;
pub mod query_history;
pub mod saved_queries;
pub mod settings;
pub mod store;
pub mod usage;
pub mod usage_history;
pub mod utilities;
pub mod vault;
pub mod view_state;
pub mod workspace_session;

pub use app_info::{AppInfo, AppInfoOutput, AppInfoParams, CapabilityInfo};

use firecraft_model::Error;

use crate::about::About;
use crate::registry::Registry;

/// Commands that were registered once and have been withdrawn, with the release that withdrew
/// each. Their IDs stay allocated in `registries/commands.txt` and are never reused.
pub const WITHDRAWN: &[Withdrawn] = &[];

/// A withdrawn command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Withdrawn {
    /// The command ID.
    pub id: &'static str,
    /// The release that withdrew it, such as `0.4.0`.
    pub release: &'static str,
}

/// The commands that only test builds register (QA-057). Their IDs are allocated like any other.
pub const TEST_ONLY: &[&str] = &["testkit.probes.write"];

/// A registry holding every built-in command.
///
/// # Errors
///
/// `Internal` if two commands share an ID or one is malformed, which a test rules out.
pub fn registry(about: About) -> Result<Registry, Error> {
    let mut registry = Registry::new();
    registry.register(AppInfo::new(about))?;
    registry.register(settings::Get)?;
    registry.register(settings::Set)?;
    registry.register(settings::Reset)?;
    registry.register(settings::Export)?;
    registry.register(settings::Import)?;
    registry.register(data::Summary)?;
    registry.register(data::Clear)?;
    registry.register(data::EraseAll)?;
    registry.register(activity::List)?;
    registry.register(activity::Get)?;
    registry.register(activity::LookUp)?;
    registry.register(activity::Export)?;
    registry.register(activity::Clear)?;
    registry.register(activity::Undo)?;
    registry.register(firestore_writes::CreateDocument)?;
    registry.register(firestore_writes::UpdateDocument)?;
    registry.register(firestore_writes::DuplicateDocument)?;
    registry.register(firestore_writes::DeleteDocument)?;
    registry.register(firestore_writes::DeleteSelected)?;
    registry.register(firestore_writes::UpdateMany)?;
    registry.register(store::Open)?;
    registry.register(connections::List)?;
    registry.register(connections::AddServiceAccount)?;
    registry.register(connections::AddAccessToken)?;
    registry.register(connections::AddProject)?;
    registry.register(connections::SetCredential)?;
    registry.register(connections::Update)?;
    registry.register(connections::Duplicate)?;
    registry.register(connections::Arrange)?;
    registry.register(connections::RemoveConnection)?;
    registry.register_short_form(connections::Remove)?;
    registry.register(connections::RemoveCredential)?;
    registry.register(connections::Test)?;
    registry.register(connections::DiscoverEmulators)?;
    registry.register(connections::AddEmulator)?;
    registry.register(projects::List)?;
    registry.register(google::SetClient)?;
    registry.register(google::CheckClient)?;
    registry.register(google::RemoveClient)?;
    registry.register(google::ListClients)?;
    registry.register(google::ListAccounts)?;
    registry.register(google::AddGoogle)?;
    registry.register(google::GrantScopes)?;
    registry.register(google::AnswerSignIn)?;
    registry.register(gcloud::DetectGcloud)?;
    registry.register(gcloud::AddGcloud)?;
    registry.register(gcloud::ConfirmGcloudLocation)?;
    registry.register(gcloud::AnswerGcloud)?;
    registry.register(gcloud::ConfirmPrincipal)?;
    registry.register(connections::CheckEmulatorAddresses)?;
    registry.register(connections::CheckCredential)?;
    registry.register(connections::CredentialUsers)?;
    registry.register(gcloud::SwitchPrincipal)?;
    // A connection's resources and their read-only marks (CON-042, CON-104, SEC-110).
    registry.register(connections::AddResource)?;
    registry.register(connections::RemoveResource)?;
    registry.register(connections::SetReadOnlyMark)?;
    // Firestore's reads and the session meter (M2: FS-160, PRD-016).
    registry.register(firestore::ListDatabases)?;
    registry.register(firestore::ListCollections)?;
    registry.register(firestore::ListDocuments)?;
    registry.register(firestore::GetDocument)?;
    // Firestore's queries (M2: FS-160, FS-047, FS-211).
    registry.register(firestore_queries::RunQuery)?;
    registry.register(firestore_queries::Aggregate)?;
    registry.register(firestore_queries::RunMany)?;
    // The saved queries and the query history (M2: FS-055, FS-056, FS-160).
    registry.register(saved_queries::List)?;
    registry.register(saved_queries::Get)?;
    registry.register(saved_queries::Save)?;
    registry.register(saved_queries::Duplicate)?;
    registry.register(saved_queries::Delete)?;
    registry.register(saved_queries::MoveFolder)?;
    registry.register(saved_queries::DeleteFolder)?;
    registry.register(saved_queries::Export)?;
    registry.register(saved_queries::Import)?;
    registry.register(saved_queries::Run)?;
    registry.register(query_files::Export)?;
    registry.register(query_files::Import)?;
    registry.register(query_history::List)?;
    registry.register(query_history::Get)?;
    registry.register(query_history::Delete)?;
    registry.register(query_history::Clear)?;
    registry.register(usage::GetSession)?;
    registry.register(usage::ResetSession)?;
    // What FireCraft keeps for itself, read and written only through these (M2: UX-359,
    // PRD-051).
    registry.register(known_names::List)?;
    registry.register(usage_history::Get)?;
    registry.register(usage_history::Clear)?;
    registry.register(workspace_session::Get)?;
    registry.register(workspace_session::Save)?;
    registry.register(data_views::List)?;
    registry.register(data_views::Save)?;
    registry.register(data_views::Delete)?;
    registry.register(data_views::GetLayout)?;
    registry.register(data_views::SaveLayout)?;
    registry.register(utilities::Generate)?;
    // The web vault's passphrase, and what it lets the user save (SEC-129, SEC-130, SEC-076).
    registry.register(vault::Status)?;
    registry.register(vault::Unlock)?;
    registry.register(vault::Set)?;
    registry.register(vault::Change)?;
    registry.register(vault::Remove)?;
    registry.register(connections::SaveCredential)?;
    // Only test builds register the probe of the safety policy (QA-057).
    #[cfg(any(test, feature = "testkit"))]
    registry.register(probe::WriteProbe::default())?;
    Ok(registry)
}
