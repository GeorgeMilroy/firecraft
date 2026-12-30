//! A connection as the settings file holds it (LOC-040, LOC-045, SEC-065, CON-027, CON-125).
//!
//! The file's form is a type of its own, [`FileConnection`], and not the store's record: the
//! record may change without changing a format that users rely on (REL-005). It holds what the
//! user chose and nothing a device keeps for itself. It has no member for a credential, a token, a
//! key, a client secret, the ID of a credential record, the confirmed location of `gcloud`, the
//! date a connection was added or last used, or anything of the device key; a file that names one
//! is refused, since the type takes no member it does not declare.
//!
//! A connection read from a file is checked as the user's own input is: the ID is a UUID version
//! 4, each setting passes the check `connections.update` or `connections.add_emulator` gives it,
//! and an emulator's address is read as one the user types (SEC-054, CON-031 to CON-034). A
//! connection that fails refuses the whole file, located by its place in the file and the member
//! that failed, never quoting the file (SEC-061, SEC-128).
//!
//! Its texts are taken in the form they are kept in (SEC-128, [`texts`]): a name, a group, a label
//! or the ID of the database opened first is marked and cut. An account that cannot be an address,
//! or that a connection of its method does not have, and the name of a resource that cannot be one
//! refuse the file.
//!
//! Version 2 of the file (LOC-071) adds six members to a connection: `projectNumber`,
//! `addedResources`, `resourceSet`, `readOnlyResources`, `skipSingleConfirmation` and
//! `automaticCounts`, with the meanings and defaults of LOC-070. A file of version 1 holds none of
//! them, and one that names any is refused; read from it, a connection takes their defaults.
//! Whatever mark a `resourceSet` entry carries in a file, it is read as from a file (SEC-065).

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;

use firecraft_clients::{EmulatorAddress, EmulatorService, ProjectId};
use firecraft_model::{Category, Error, StaticText, text};
use firecraft_ports::PlatformKind;
use firecraft_ports::egress::EMULATOR_HOSTS_FIXED;
use firecraft_store::records::{
    ConnectionRecord, Environment, Method, ProjectNumber, RecordId, Resource, ResourceKind,
    ResourceMark, ResourceSetEntry, ResourceSetKind, UserProject,
};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::emulators::{addresses, stored};
use super::texts::{self, is_resource_name};
use super::view::{MethodName, Tag};
use crate::settings::FILE_INVALID_SECTION;

/// The most connections a settings file may hold (SEC-061): an import saves them in one batch of
/// the store, which this keeps far below the size every adapter of the store takes at once.
pub const MAX_FILE_CONNECTIONS: usize = 1_000;

/// The most requests a connection may run at once, as `connections.update` allows (ARC-044).
pub const MAX_REQUEST_CONCURRENCY: u8 = 64;

/// How a connection signs in, as the file names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum FileMethod {
    /// A service account key (CON-010); the key itself is never in the file.
    ServiceAccountKey,
    /// The user's `gcloud` sign-in (CON-021); its confirmed location is never in the file.
    Gcloud,
    /// A pasted token (CON-026); the token is never in the file (CON-027).
    PastedToken,
    /// Emulators (CON-030).
    Emulator,
    /// A Google sign-in (CON-080); the OAuth client and the sign-in are never in the file.
    GoogleSignIn,
}

impl From<Method> for FileMethod {
    fn from(method: Method) -> Self {
        match method {
            Method::ServiceAccountKey => Self::ServiceAccountKey,
            Method::Gcloud => Self::Gcloud,
            Method::PastedToken => Self::PastedToken,
            Method::Emulator => Self::Emulator,
            Method::GoogleSignIn => Self::GoogleSignIn,
        }
    }
}

impl From<FileMethod> for Method {
    fn from(method: FileMethod) -> Self {
        match method {
            FileMethod::ServiceAccountKey => Self::ServiceAccountKey,
            FileMethod::Gcloud => Self::Gcloud,
            FileMethod::PastedToken => Self::PastedToken,
            FileMethod::Emulator => Self::Emulator,
            FileMethod::GoogleSignIn => Self::GoogleSignIn,
        }
    }
}

/// The environment tag, as the file names it (SEC-051).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum FileTag {
    /// Production.
    Production,
    /// Staging.
    Staging,
    /// Development.
    Development,
    /// Local: emulators only (CON-033).
    Local,
}

impl From<Environment> for FileTag {
    fn from(environment: Environment) -> Self {
        match environment {
            Environment::Production => Self::Production,
            Environment::Staging => Self::Staging,
            Environment::Development => Self::Development,
            Environment::Local => Self::Local,
        }
    }
}

impl From<FileTag> for Environment {
    fn from(tag: FileTag) -> Self {
        match tag {
            FileTag::Production => Self::Production,
            FileTag::Staging => Self::Staging,
            FileTag::Development => Self::Development,
            FileTag::Local => Self::Local,
        }
    }
}

/// An emulator's service, as the file names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum FileService {
    /// Cloud Firestore.
    Firestore,
    /// Authentication.
    Authentication,
    /// Realtime Database.
    RealtimeDatabase,
    /// Cloud Storage for Firebase.
    CloudStorage,
}

impl From<EmulatorService> for FileService {
    fn from(service: EmulatorService) -> Self {
        match service {
            EmulatorService::Firestore => Self::Firestore,
            EmulatorService::Authentication => Self::Authentication,
            EmulatorService::RealtimeDatabase => Self::RealtimeDatabase,
            EmulatorService::CloudStorage => Self::CloudStorage,
        }
    }
}

impl From<FileService> for EmulatorService {
    fn from(service: FileService) -> Self {
        match service {
            FileService::Firestore => Self::Firestore,
            FileService::Authentication => Self::Authentication,
            FileService::RealtimeDatabase => Self::RealtimeDatabase,
            FileService::CloudStorage => Self::CloudStorage,
        }
    }
}

/// One emulator of an emulator connection: its service and its address as the user types one,
/// `http://127.0.0.1:8080` (CON-031, CON-121, CON-122).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileEmulator {
    /// The service.
    pub service: FileService,
    /// The address: scheme, host and port.
    pub address: String,
}

impl fmt::Debug for FileEmulator {
    // A host the user typed may name a machine (SEC-041).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileEmulator")
            .field("service", &self.service)
            .field("address", &"<address>")
            .finish()
    }
}

/// The quota project of a connection's requests (CON-023), as the file holds it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum FileQuotaProject {
    /// The connection's own project, the default.
    ConnectionProject,
    /// Another project.
    Project {
        /// Its ID.
        #[serde(rename = "projectId")]
        project_id: String,
    },
    /// No `x-goog-user-project` header: a Google sign-in connection only (CON-023).
    None,
}

impl fmt::Debug for FileQuotaProject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ConnectionProject => "ConnectionProject",
            Self::Project { .. } => "Project(<identifier>)",
            Self::None => "None",
        })
    }
}

/// The kind of a resource of a connection, as the file names it (CON-042, SEC-110).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum FileResourceKind {
    /// A Firestore database, by its ID.
    FirestoreDatabase,
    /// A Realtime Database instance, by its name.
    DatabaseInstance,
    /// A Cloud Storage bucket, by its name.
    Bucket,
}

impl From<ResourceKind> for FileResourceKind {
    fn from(kind: ResourceKind) -> Self {
        match kind {
            ResourceKind::FirestoreDatabase => Self::FirestoreDatabase,
            ResourceKind::DatabaseInstance => Self::DatabaseInstance,
            ResourceKind::Bucket => Self::Bucket,
        }
    }
}

impl From<FileResourceKind> for ResourceKind {
    fn from(kind: FileResourceKind) -> Self {
        match kind {
            FileResourceKind::FirestoreDatabase => Self::FirestoreDatabase,
            FileResourceKind::DatabaseInstance => Self::DatabaseInstance,
            FileResourceKind::Bucket => Self::Bucket,
        }
    }
}

/// A resource of a connection by its kind and name: one the user added by hand (CON-042,
/// CON-104) or one marked read-only (SEC-110).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileResource {
    /// The kind.
    pub kind: FileResourceKind,
    /// The database ID, the instance's name or the bucket's name.
    #[schemars(with = "NameText")]
    pub name: String,
}

impl fmt::Debug for FileResource {
    // A resource's name is an identifier (SEC-041).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileResource")
            .field("kind", &self.kind)
            .field("name", &"<identifier>")
            .finish()
    }
}

impl From<&Resource> for FileResource {
    fn from(resource: &Resource) -> Self {
        Self {
            kind: resource.kind.into(),
            name: resource.name.clone(),
        }
    }
}

/// The kind of an entry of a resource set (SEC-027), as the file names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum FileResourceSetKind {
    /// A Realtime Database instance, by its host.
    DatabaseInstance,
    /// A Cloud Storage bucket, by its name.
    Bucket,
}

impl From<ResourceSetKind> for FileResourceSetKind {
    fn from(kind: ResourceSetKind) -> Self {
        match kind {
            ResourceSetKind::DatabaseInstance => Self::DatabaseInstance,
            ResourceSetKind::Bucket => Self::Bucket,
        }
    }
}

impl From<FileResourceSetKind> for ResourceSetKind {
    fn from(kind: FileResourceSetKind) -> Self {
        match kind {
            FileResourceSetKind::DatabaseInstance => Self::DatabaseInstance,
            FileResourceSetKind::Bucket => Self::Bucket,
        }
    }
}

/// How an entry came into a resource set on the device that wrote the file (LOC-070). A reader
/// takes every entry as from a file, whatever its mark (SEC-065).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum FileResourceMark {
    /// Found by discovery.
    Discovered,
    /// Added and confirmed by the user.
    Confirmed,
    /// From a settings file.
    FromFile,
}

impl From<ResourceMark> for FileResourceMark {
    fn from(mark: ResourceMark) -> Self {
        match mark {
            ResourceMark::Discovered => Self::Discovered,
            ResourceMark::Confirmed => Self::Confirmed,
            ResourceMark::FromFile => Self::FromFile,
        }
    }
}

/// An entry of a connection's resource set (SEC-027), as the file holds it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileResourceSetEntry {
    /// The kind.
    pub kind: FileResourceSetKind,
    /// The instance's host or the bucket's name.
    #[schemars(with = "NameText")]
    pub name: String,
    /// How it came into the set where the file was written; read as from a file.
    pub mark: FileResourceMark,
}

impl fmt::Debug for FileResourceSetEntry {
    // A host or a bucket's name is an identifier (SEC-041).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileResourceSetEntry")
            .field("kind", &self.kind)
            .field("name", &"<identifier>")
            .field("mark", &self.mark)
            .finish()
    }
}

/// The pattern of a project number in the file's schema: what [`ProjectNumber::parse`] reads,
/// 1 to 20 ASCII digits without a leading zero.
pub const PROJECT_NUMBER_PATTERN: &str = "^[1-9][0-9]{0,19}$";

/// The schema of a project number in the file: the text [`ProjectNumber::parse`] reads.
enum ProjectNumberText {}

impl JsonSchema for ProjectNumberText {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("ProjectNumberText")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": PROJECT_NUMBER_PATTERN,
        })
    }
}

/// The schema of a resource's name or host in the file: not empty, as the reader requires.
enum NameText {}

impl JsonSchema for NameText {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("NameText")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "minLength": 1,
        })
    }
}

/// The schema of a list of resources in the file: none twice, as the reader requires; an entry
/// holds only its kind and name, so two entries alike are one resource named twice.
enum UniqueResources {}

impl JsonSchema for UniqueResources {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("UniqueResources")
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "array",
            "items": generator.subschema_for::<FileResource>(),
            "uniqueItems": true,
        })
    }
}

/// The members of a connection that version 2 of the file adds (LOC-071), by their name in the
/// file: a file of version 1 that names one is refused.
pub const VERSION_2_MEMBERS: [&str; 6] = [
    "projectNumber",
    "addedResources",
    "resourceSet",
    "readOnlyResources",
    "skipSingleConfirmation",
    "automaticCounts",
];

/// A connection as the settings file holds it (LOC-045, LOC-071). Member names are in camel case, like
/// the file's header. A member this type does not declare refuses the file: there is no member
/// for a credential or anything else a device keeps for itself.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileConnection {
    /// Its ID: a UUID version 4, lower case (LOC-045).
    pub id: String,
    /// The name the user gave it.
    pub name: String,
    /// The project ID.
    pub project_id: String,
    /// How it signs in.
    pub method: FileMethod,
    /// The environment tag (SEC-051). A real project's connection without one is tagged
    /// Production, and an emulator connection is always Local (CON-033).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<FileTag>,
    /// Whether it is read-only (SEC-050).
    #[serde(default)]
    pub read_only: bool,
    /// The principal's address as FireCraft shows it; absent while it is unknown (CON-021,
    /// CON-029).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal: Option<String>,
    /// The label the user typed for a pasted token's principal (CON-029).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_label: Option<String>,
    /// The quota project (CON-023).
    pub quota_project: FileQuotaProject,
    /// The emulators of an emulator connection; absent for any other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub emulators: Vec<FileEmulator>,
    /// The user's group, one level deep (CON-061).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The colour, 1 to 8 (CON-112).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<u8>,
    /// The user's notes.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// The Firestore database opened first.
    pub default_database: String,
    /// How many requests may run at once, 1 to 64 (ARC-044).
    pub request_concurrency: u8,
    /// The project number, once it has been read (CON-040); absent until then: 1 to 20 digits
    /// without a leading zero. From version 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<ProjectNumberText>")]
    pub project_number: Option<String>,
    /// The resources the user added by hand (CON-042, CON-104), none twice. From version 2.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "UniqueResources")]
    pub added_resources: Vec<FileResource>,
    /// The resource set (SEC-027); every entry is read as from a file (SEC-065). From
    /// version 2.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resource_set: Vec<FileResourceSetEntry>,
    /// The resources marked read-only (SEC-110), none twice. From version 2.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "UniqueResources")]
    pub read_only_resources: Vec<FileResource>,
    /// The skip of SEC-113, off unless the user turned it on. From version 2.
    #[serde(default, skip_serializing_if = "is_false")]
    pub skip_single_confirmation: bool,
    /// The automatic counts of FS-202, off unless the user turned them on. From version 2.
    #[serde(default, skip_serializing_if = "is_false")]
    pub automatic_counts: bool,
}

/// Whether `value` is false: such a member is left out of the file, as its default.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
const fn is_false(value: &bool) -> bool {
    !*value
}

impl fmt::Debug for FileConnection {
    // A name, a project ID and an address are identifiers, kept out of `Debug` (SEC-041).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileConnection")
            .field("id", &self.id)
            .field("method", &self.method)
            .field("environment", &self.environment)
            .field("read_only", &self.read_only)
            .field("quota_project", &self.quota_project)
            .field("emulators", &self.emulators)
            .field("colour", &self.colour)
            .field("request_concurrency", &self.request_concurrency)
            .field("added_resources", &self.added_resources)
            .field("resource_set", &self.resource_set)
            .field("read_only_resources", &self.read_only_resources)
            .field("skip_single_confirmation", &self.skip_single_confirmation)
            .field("automatic_counts", &self.automatic_counts)
            .finish_non_exhaustive()
    }
}

/// `address` as the user types it: `<scheme>://<host>:<port>`.
fn address_text(address: &EmulatorAddress) -> String {
    format!(
        "{}://{}:{}",
        address.scheme().as_str(),
        address.host().url_text(),
        address.port()
    )
}

impl FileConnection {
    /// The file's form of the saved connection `record`: what the user chose, nothing of the
    /// credential it uses and nothing this device keeps for itself.
    #[must_use]
    pub fn of(record: &ConnectionRecord) -> Self {
        Self {
            id: record.id.as_str().to_owned(),
            name: record.name.clone(),
            project_id: record.project_id.clone(),
            method: record.method.into(),
            environment: Some(record.environment.into()),
            read_only: record.read_only,
            // What an import would refuse is not written either.
            principal: record
                .principal
                .clone()
                .filter(|principal| texts::may_claim(record.method, principal)),
            principal_label: record.principal_label.clone(),
            quota_project: match &record.user_project {
                UserProject::ConnectionProject => FileQuotaProject::ConnectionProject,
                UserProject::Project(project_id) => FileQuotaProject::Project {
                    project_id: project_id.clone(),
                },
                UserProject::NoHeader => FileQuotaProject::None,
            },
            emulators: addresses(record)
                .iter()
                .map(|(service, address)| FileEmulator {
                    service: (*service).into(),
                    address: address_text(address),
                })
                .collect(),
            group: record.group.clone(),
            colour: record.colour,
            notes: record.notes.clone(),
            default_database: record.default_database.clone(),
            request_concurrency: record.request_concurrency,
            project_number: record
                .project_number
                .as_ref()
                .map(|number| number.as_str().to_owned()),
            added_resources: record.added_resources.iter().map(Into::into).collect(),
            resource_set: record
                .resource_set
                .iter()
                .map(|entry| FileResourceSetEntry {
                    kind: entry.kind.into(),
                    name: entry.name.clone(),
                    mark: entry.mark.into(),
                })
                .collect(),
            // An import refuses the others: they stay here ([`keep_unwritten_marks`]).
            read_only_resources: record
                .read_only_resources
                .iter()
                .filter(|resource| is_resource_name(&resource.name))
                .map(Into::into)
                .collect(),
            skip_single_confirmation: record.skip_single_confirmation,
            automatic_counts: record.automatic_counts,
        }
    }

    /// The method as the commands' answers name it.
    #[must_use]
    pub fn method_name(&self) -> MethodName {
        Method::from(self.method).into()
    }

    /// The tag the connection is saved with: Local for an emulator connection (CON-033), the
    /// file's for any other, and Production when the file gives none (SEC-051).
    #[must_use]
    pub fn tag(&self) -> Tag {
        match (self.method, self.environment) {
            (FileMethod::Emulator, _) => Tag::Local,
            (_, Some(tag)) => Environment::from(tag).into(),
            (_, None) => Tag::Production,
        }
    }

    /// The connection as it would be saved: with its texts in the form they are kept in, its ID, no
    /// credential, at the first place, and neither added nor used yet. `item` is its place in the file, from 1, for a refusal.
    ///
    /// # Errors
    ///
    /// [`FILE_INVALID_SECTION`] located by the facts `section` (`connections`), `item` and
    /// `member`, and `cause` with the code of the check that failed where there is one.
    pub fn record(&self, item: usize) -> Result<ConnectionRecord, Error> {
        let refused = |member: StaticText| refusal(item, member);
        let id = RecordId::parse(&self.id).ok_or_else(|| refused(text!("id")))?;
        if self.name.trim().is_empty() {
            return Err(refused(text!("name")));
        }
        ProjectId::parse(&self.project_id).map_err(|error| {
            refused(text!("projectId")).with_fact(text!("cause"), error.code().text())
        })?;
        let method = Method::from(self.method);
        let environment = match (self.method, self.environment) {
            (FileMethod::Emulator, None | Some(FileTag::Local)) => Environment::Local,
            // An emulator is always Local, and Local is the emulators' alone (CON-033).
            (FileMethod::Emulator, Some(_)) | (_, Some(FileTag::Local)) => {
                return Err(refused(text!("environment")));
            }
            (_, Some(tag)) => tag.into(),
            (_, None) => Environment::Production,
        };
        let claims = |principal: &String| texts::may_claim(method, principal);
        if !self.principal.as_ref().is_none_or(claims) {
            return Err(refused(text!("principal")));
        }
        let principal_label = match &self.principal_label {
            Some(label) if method != Method::PastedToken || label.is_empty() => {
                return Err(refused(text!("principalLabel")));
            }
            other => other.clone(),
        };
        let user_project = match &self.quota_project {
            FileQuotaProject::ConnectionProject => UserProject::ConnectionProject,
            FileQuotaProject::Project { project_id } => {
                ProjectId::parse(project_id).map_err(|error| {
                    refused(text!("quotaProject")).with_fact(text!("cause"), error.code().text())
                })?;
                UserProject::Project(project_id.clone())
            }
            FileQuotaProject::None if method == Method::GoogleSignIn => UserProject::NoHeader,
            FileQuotaProject::None => return Err(refused(text!("quotaProject"))),
        };
        let emulators = self.hosts(item, PlatformKind::Desktop, true)?;
        if self
            .group
            .as_ref()
            .is_some_and(|group| group.trim().is_empty())
        {
            return Err(refused(text!("group")));
        }
        if self.colour.is_some_and(|colour| !(1..=8).contains(&colour)) {
            return Err(refused(text!("colour")));
        }
        // A blank one is taken as the one that every project may have, as in the store.
        if self.default_database.is_empty() {
            return Err(refused(text!("defaultDatabase")));
        }
        if !(1..=MAX_REQUEST_CONCURRENCY).contains(&self.request_concurrency) {
            return Err(refused(text!("requestConcurrency")));
        }
        // The file's number is checked for its form and never taken: a number admits requests
        // that name the project by it (SEC-027), so a connection holds only the one its own
        // `projects.get` returned (CON-040). An import keeps the saved connection's number while
        // the project is the same.
        if let Some(number) = &self.project_number
            && ProjectNumber::parse(number).is_none()
        {
            return Err(refused(text!("projectNumber")));
        }
        let added_resources =
            resources(&self.added_resources).ok_or_else(|| refused(text!("addedResources")))?;
        let read_only_resources = resources(&self.read_only_resources)
            .ok_or_else(|| refused(text!("readOnlyResources")))?;
        let mut resource_set: Vec<ResourceSetEntry> = Vec::with_capacity(self.resource_set.len());
        let mut names = HashSet::with_capacity(self.resource_set.len());
        for entry in &self.resource_set {
            let kind = ResourceSetKind::from(entry.kind);
            let is_new = names.insert((entry.kind, entry.name.as_str()));
            if !is_resource_name(&entry.name) || !is_new {
                return Err(refused(text!("resourceSet")));
            }
            // A file never gives an entry the mark of discovery or of the user's confirmation
            // (LOC-071, SEC-065).
            resource_set.push(ResourceSetEntry {
                kind,
                name: entry.name.clone(),
                mark: ResourceMark::FromFile,
            });
        }
        let mut record = ConnectionRecord::new(
            id,
            self.name.clone(),
            self.project_id.clone(),
            method,
            environment,
            self.principal.clone(),
            None,
        );
        record.read_only = self.read_only;
        record.principal_label = principal_label;
        record.user_project = user_project;
        record.emulators = emulators
            .iter()
            .map(|(service, address)| stored(*service, address))
            .collect();
        record.group.clone_from(&self.group);
        record.colour = self.colour;
        record.notes.clone_from(&self.notes);
        record.default_database.clone_from(&self.default_database);
        record.request_concurrency = self.request_concurrency;
        record.project_number = None;
        record.added_resources = added_resources;
        record.resource_set = resource_set;
        record.read_only_resources = read_only_resources;
        record.skip_single_confirmation = self.skip_single_confirmation;
        record.automatic_counts = self.automatic_counts;
        Ok(texts::as_kept(record))
    }

    /// The emulators of the connection, each address read as the user's own on `platform`, where
    /// a host other than loopback is taken only when `accepts_hosts` (CON-031, CON-035, CON-121,
    /// CON-122, SEC-054): an emulator connection has one to four, each service once; any other
    /// connection has none.
    ///
    /// # Errors
    ///
    /// [`FILE_INVALID_SECTION`] located as in [`FileConnection::record`], with the member
    /// `emulators` and the code of the address's refusal as `cause`.
    pub fn hosts(
        &self,
        item: usize,
        platform: PlatformKind,
        accepts_hosts: bool,
    ) -> Result<Vec<(EmulatorService, EmulatorAddress)>, Error> {
        let refused = || refusal(item, text!("emulators"));
        if self.method != FileMethod::Emulator {
            return if self.emulators.is_empty() {
                Ok(Vec::new())
            } else {
                Err(refused())
            };
        }
        if self.emulators.is_empty() {
            return Err(refused());
        }
        let mut read: Vec<(EmulatorService, EmulatorAddress)> = Vec::new();
        for emulator in &self.emulators {
            let service = EmulatorService::from(emulator.service);
            if read.iter().any(|(seen, _)| *seen == service) {
                return Err(refused());
            }
            let address = EmulatorAddress::parse(&emulator.address, platform)
                .map_err(|error| refused().with_fact(text!("cause"), error.code().text()))?;
            // As adding refuses it where the egress policy was fixed when it was built (SEC-070).
            if !address.host().is_loopback() && !accepts_hosts {
                return Err(refused().with_fact(text!("cause"), EMULATOR_HOSTS_FIXED.text()));
            }
            read.push((service, address));
        }
        Ok(read)
    }
}

impl FileConnection {
    /// Why this platform cannot use the connection, which [`FileConnection::record`] has taken:
    /// the code of the check its emulators' addresses fail here, read as the user's own on
    /// `platform` with `accepts_hosts` (CON-035, SEC-054); `None` when it can be used. Such a
    /// connection does not refuse the file: an import leaves it out (LOC-040).
    #[must_use]
    pub fn unusable_here(&self, platform: PlatformKind, accepts_hosts: bool) -> Option<String> {
        let error = self.hosts(0, platform, accepts_hosts).err()?;
        Some(
            error
                .fact(text!("cause").as_str())
                .and_then(|cause| cause.as_text().map(str::to_owned))
                .unwrap_or_else(|| error.code().as_str().to_owned()),
        )
    }
}

/// `resources` as the record holds them; `None` when one has no name that a resource can have, or
/// one is named twice.
fn resources(resources: &[FileResource]) -> Option<Vec<Resource>> {
    let mut read: Vec<Resource> = Vec::with_capacity(resources.len());
    let mut names = HashSet::with_capacity(resources.len());
    for resource in resources {
        let is_new = names.insert((resource.kind, resource.name.as_str()));
        if !is_resource_name(&resource.name) || !is_new {
            return None;
        }
        read.push(Resource {
            kind: ResourceKind::from(resource.kind),
            name: resource.name.clone(),
        });
    }
    Some(read)
}

/// The refusal of the connection at `item` (from 1) of the file, for its member `member`, as the
/// file names it.
fn refusal(item: usize, member: StaticText) -> Error {
    section_refusal()
        .with_fact(text!("item"), item)
        .with_fact(text!("member"), member)
}

/// The refusal of the `connections` section as a whole.
pub(crate) fn section_refusal() -> Error {
    Error::new(Category::InvalidInput, FILE_INVALID_SECTION)
        .with_fact(text!("section"), text!("connections"))
}

/// Reads the `connections` section of a settings file of format `version`: a list of at most
/// [`MAX_FILE_CONNECTIONS`] connections, each checked by [`FileConnection::record`], no ID twice.
/// A connection of a file of version 1 holds none of [`VERSION_2_MEMBERS`], and takes their
/// defaults (LOC-071).
///
/// # Errors
///
/// [`FILE_INVALID_SECTION`], located by the facts `section`, `item` and `member`, or `item` and
/// `problem` `shape` (also for a member of version 2 in a file of version 1); or with `problem`
/// `too_many` and `limit`, or `not_a_list`, for the section as a whole.
pub fn read_section(value: &Value, version: u64) -> Result<Vec<FileConnection>, Error> {
    let Value::Array(items) = value else {
        return Err(section_refusal().with_fact(text!("problem"), text!("not_a_list")));
    };
    if items.len() > MAX_FILE_CONNECTIONS {
        return Err(section_refusal()
            .with_fact(text!("problem"), text!("too_many"))
            .with_fact(text!("limit"), MAX_FILE_CONNECTIONS));
    }
    let mut read: Vec<FileConnection> = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let place = index.saturating_add(1);
        let shape = || {
            section_refusal()
                .with_fact(text!("item"), place)
                .with_fact(text!("problem"), text!("shape"))
        };
        if version < 2
            && VERSION_2_MEMBERS
                .iter()
                .any(|member| item.get(member).is_some())
        {
            return Err(shape());
        }
        let connection: FileConnection = crate::params::from_value(item).map_err(|_| shape())?;
        connection.record(place)?;
        if read.iter().any(|earlier| earlier.id == connection.id) {
            return Err(refusal(place, text!("id")).with_fact(text!("problem"), text!("duplicate")));
        }
        read.push(connection);
    }
    Ok(read)
}

// ----- what replacing a saved connection changes ------------------------------------------------

/// A setting of a connection that an import can change, by its parameter's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Member {
    /// The name.
    Name,
    /// The project ID.
    ProjectId,
    /// How it signs in.
    Method,
    /// The environment tag (SEC-051).
    Environment,
    /// Read-only (SEC-050).
    ReadOnly,
    /// The principal.
    Principal,
    /// The label of a pasted token's principal (CON-029).
    PrincipalLabel,
    /// The quota project (CON-023).
    QuotaProject,
    /// The emulators' hosts (SEC-054).
    Emulators,
    /// The group (CON-061).
    Group,
    /// The colour (CON-112).
    Colour,
    /// The notes.
    Notes,
    /// The Firestore database opened first.
    DefaultDatabase,
    /// The request concurrency (ARC-044).
    RequestConcurrency,
    /// The project number (CON-040).
    ProjectNumber,
    /// The resources added by hand (CON-042, CON-104).
    AddedResources,
    /// The resource set (SEC-027), by kind and name: a mark alone is no difference, since every
    /// entry of a file is read as from a file.
    ResourceSet,
    /// The resources marked read-only (SEC-110).
    ReadOnlyResources,
    /// The skip of SEC-113.
    SkipSingleConfirmation,
    /// The automatic counts of FS-202.
    AutomaticCounts,
}

impl Member {
    /// Every member, in the order an import lists its differences.
    pub const ALL: [Self; 20] = [
        Self::Name,
        Self::ProjectId,
        Self::Method,
        Self::Environment,
        Self::ReadOnly,
        Self::Principal,
        Self::PrincipalLabel,
        Self::QuotaProject,
        Self::Emulators,
        Self::Group,
        Self::Colour,
        Self::Notes,
        Self::DefaultDatabase,
        Self::RequestConcurrency,
        Self::ProjectNumber,
        Self::AddedResources,
        Self::ResourceSet,
        Self::ReadOnlyResources,
        Self::SkipSingleConfirmation,
        Self::AutomaticCounts,
    ];

    /// Its name in the file.
    const fn in_file(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::ProjectId => "projectId",
            Self::Method => "method",
            Self::Environment => "environment",
            Self::ReadOnly => "readOnly",
            Self::Principal => "principal",
            Self::PrincipalLabel => "principalLabel",
            Self::QuotaProject => "quotaProject",
            Self::Emulators => "emulators",
            Self::Group => "group",
            Self::Colour => "colour",
            Self::Notes => "notes",
            Self::DefaultDatabase => "defaultDatabase",
            Self::RequestConcurrency => "requestConcurrency",
            Self::ProjectNumber => "projectNumber",
            Self::AddedResources => "addedResources",
            Self::ResourceSet => "resourceSet",
            Self::ReadOnlyResources => "readOnlyResources",
            Self::SkipSingleConfirmation => "skipSingleConfirmation",
            Self::AutomaticCounts => "automaticCounts",
        }
    }

    /// What a change of it must be confirmed as on its own (SEC-065): the hosts, the
    /// environment tag, the read-only state, the resource set and the read-only marks. The skip
    /// of SEC-113 and the automatic counts are confirmed whenever they are on, changed or not
    /// ([`weakening_keys`]).
    const fn confirmed_as(self) -> Option<Confirmed> {
        match self {
            Self::Emulators => Some(Confirmed::Hosts),
            Self::Environment => Some(Confirmed::Environment),
            Self::ReadOnly => Some(Confirmed::ReadOnly),
            Self::ResourceSet => Some(Confirmed::ResourceSet),
            Self::ReadOnlyResources => Some(Confirmed::ReadOnlyMarks),
            _ => None,
        }
    }
}

/// A change that replacing a saved connection applies only once it is confirmed on its own
/// (SEC-065).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Confirmed {
    /// Its emulators' hosts change.
    Hosts,
    /// Its environment tag changes.
    Environment,
    /// Its read-only state changes.
    ReadOnly,
    /// The link to its credential is dropped: the method, the project or the principal changes.
    Credential,
    /// Its resource set changes (SEC-027).
    ResourceSet,
    /// Its read-only marks of resources change (SEC-110).
    ReadOnlyMarks,
    /// It is added or changed with the skip of SEC-113 on (LOC-071).
    SkipSingleConfirmation,
    /// It is added or changed with the automatic counts of FS-202 on (LOC-071).
    AutomaticCounts,
}

impl Confirmed {
    const fn word(self) -> &'static str {
        match self {
            Self::Hosts => "hosts",
            Self::Environment => "environment",
            Self::ReadOnly => "read_only",
            Self::Credential => "credential",
            Self::ResourceSet => "resource_set",
            Self::ReadOnlyMarks => "read_only_marks",
            Self::SkipSingleConfirmation => "skip_single_confirmation",
            Self::AutomaticCounts => "automatic_counts",
        }
    }
}

/// The key that confirms `what` for the connection `id` in `settings.import`'s `confirmed`:
/// `connection:<id>:hosts`, `…:environment`, `…:read_only`, `…:credential`, `…:resource_set`,
/// `…:read_only_marks`, `…:skip_single_confirmation` or `…:automatic_counts`. A setting's key
/// never holds a colon, so neither can be taken for the other.
#[must_use]
pub fn confirmation_key(id: &str, what: Confirmed) -> String {
    format!("connection:{id}:{}", what.word())
}

/// One difference between a saved connection and the file's connection of the same ID.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Difference {
    /// What differs.
    pub member: Member,
    /// The saved connection's value, as the file would write it; `null` when it has none. An
    /// account that an export leaves out is here in the form it is shown in.
    pub saved: Value,
    /// The file's value; `null` when it has none.
    pub file: Value,
    /// The key that confirms this change in `confirmed`, when it must be confirmed on its own
    /// before a replace applies it (SEC-065).
    pub confirm: Option<String>,
}

/// A resource that a list of a connection names.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ResourceNamed<'a> {
    /// Its kind; a resource set has two of them.
    pub kind: FileResourceKind,
    /// Its name.
    pub name: &'a str,
}

impl Difference {
    /// The saved value read as the file's type `T` of the member, such as [`FileMethod`],
    /// [`FileTag`], [`FileQuotaProject`] or a list of [`FileEmulator`]; `None` when it has none
    /// or is not one.
    #[must_use]
    pub fn saved_as<T: serde::de::DeserializeOwned>(&self) -> Option<T> {
        T::deserialize(&self.saved).ok()
    }

    /// The resources that the file names, or the saved connection, where the member is a list of
    /// them: the resource set, those that were added or those that are read-only. How an entry
    /// came into the resource set is not among what is compared, and not read here.
    #[must_use]
    pub fn resources(&self, file: bool) -> Vec<ResourceNamed<'_>> {
        let value = if file { &self.file } else { &self.saved };
        let is_list = matches!(
            self.member,
            Member::ResourceSet | Member::AddedResources | Member::ReadOnlyResources
        );
        let entries = value.as_array().filter(|_| is_list);
        let entries = entries.map(Vec::as_slice).unwrap_or_default();
        entries
            .iter()
            .filter_map(|entry| {
                Some(ResourceNamed {
                    kind: FileResourceKind::deserialize(entry.get("kind")?).ok()?,
                    name: entry.get("name")?.as_str()?,
                })
            })
            .collect()
    }

    /// The file's value read as the member's type `T`, as [`Difference::saved_as`] reads it.
    #[must_use]
    pub fn file_as<T: serde::de::DeserializeOwned>(&self) -> Option<T> {
        T::deserialize(&self.file).ok()
    }
}

/// Every difference between the saved connection `saved` and the connection `incoming` read
/// from the file, in the order of [`Member::ALL`].
#[must_use]
pub fn differences(saved: &ConnectionRecord, incoming: &ConnectionRecord) -> Vec<Difference> {
    let saved_form = serde_json::to_value(FileConnection::of(saved)).unwrap_or(Value::Null);
    let file_form = serde_json::to_value(FileConnection::of(incoming)).unwrap_or(Value::Null);
    let member = |form: &Value, name: &str| {
        let mut value = form.get(name).cloned().unwrap_or(Value::Null);
        if name == Member::ResourceSet.in_file()
            && let Value::Array(entries) = &mut value
        {
            for entry in entries {
                if let Value::Object(entry) = entry {
                    entry.remove("mark");
                }
            }
        }
        value
    };
    Member::ALL
        .iter()
        // A file's project number is never taken, so it is never a difference (CON-040).
        .filter(|which| **which != Member::ProjectNumber)
        .filter_map(|which| {
            let mut before = member(&saved_form, which.in_file());
            if *which == Member::Principal
                && is_left_out(saved)
                && !keeps_credential(saved, incoming)
            {
                // A replace would forget it.
                before = saved.principal.as_deref().map(texts::kept).into();
            }
            let after = member(&file_form, which.in_file());
            (before != after).then(|| Difference {
                member: *which,
                saved: before,
                file: after,
                confirm: which
                    .confirmed_as()
                    .map(|what| confirmation_key(saved.id.as_str(), what)),
            })
        })
        .collect()
}

/// The keys that confirm, item by item, the settings of `incoming` that are less safe, for an
/// import that adds it or changes it (LOC-071, SEC-065): the skip of SEC-113 and the automatic
/// counts of FS-202, each when it is on.
#[must_use]
pub fn weakening_keys(incoming: &ConnectionRecord) -> Vec<String> {
    let id = incoming.id.as_str();
    [
        (
            incoming.skip_single_confirmation,
            Confirmed::SkipSingleConfirmation,
        ),
        (incoming.automatic_counts, Confirmed::AutomaticCounts),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, what)| confirmation_key(id, what))
    .collect()
}

/// Whether replacing `saved` by `incoming` keeps the link to `saved`'s credential: only when the
/// method, the project and the principal stay the same, so that a file can never point a
/// credential the user holds at another project or account. A principal that a credential named but
/// that is not written to a file, for an import would refuse it, stays the same when the file
/// names none.
#[must_use]
pub fn keeps_credential(saved: &ConnectionRecord, incoming: &ConnectionRecord) -> bool {
    saved.method == incoming.method
        && saved.project_id == incoming.project_id
        && (saved.principal == incoming.principal
            || is_left_out(saved) && incoming.principal.is_none())
}

/// The read-only marks of `saved` that no file can name, for an earlier version took their names.
pub(crate) fn unwritten_marks(saved: &ConnectionRecord) -> impl Iterator<Item = &Resource> {
    let marks = saved.read_only_resources.iter();
    marks.filter(|resource| !is_resource_name(&resource.name))
}

/// Gives `record`, which replaces `saved` or is saved as a copy of it, the [`unwritten_marks`] of
/// `saved`: a file without them does not ask for them to go (SEC-110).
pub(crate) fn keep_unwritten_marks(saved: &ConnectionRecord, record: &mut ConnectionRecord) {
    let unwritten = unwritten_marks(saved).cloned();
    record.read_only_resources.extend(unwritten);
}

/// Whether an export leaves the principal of `saved` out, which a credential named.
fn is_left_out(saved: &ConnectionRecord) -> bool {
    let principal = saved.principal.as_ref();
    principal.is_some_and(|principal| !texts::may_claim(saved.method, principal))
}

#[cfg(test)]
mod tests;
