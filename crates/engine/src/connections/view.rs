//! What the connection commands take and give: a connection as Home and the switcher show it
//! (UX-360, CON-061, CON-108), its state (CON-053, CON-127), the connection test's report
//! (CON-002, CON-103) and the codes of their refusals. Text that came from outside FireCraft
//! (an account's address, a project's name and ID as Google lists them, what an error answer
//! names) is given cleaned, with the whole cleaned value for the details (SEC-128).

use firecraft_auth::pasted::{ReadOnlyEnforcement, read_only_enforcement};
use firecraft_auth::token_info::CredentialKind as AuthKind;
use firecraft_auth::{Access, ScopeNeed};
use firecraft_clients::{
    ConnectionTest, Principal, ProjectId, ReceivedText, Remedy, Service, ServiceResult, command,
    remedy,
};
use firecraft_model::{
    Category, Error, ErrorCode, FactValue, OutsideText, StaticText, UtcTime, error_code, text,
};
use firecraft_store::keeping::CredentialHome;
use firecraft_store::records::{
    ConnectionRecord, Environment, Method, RecordId, Resource, ResourceKind, ResourceMark,
    ResourceSetKind, UserProject,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Held, Holding, Net, access};

/// No connection has the ID given.
pub const UNKNOWN: ErrorCode = error_code!("connections.unknown");
/// The ID given is not a connection ID.
pub const ID_INVALID: ErrorCode = error_code!("connections.id_invalid");
/// The program was given no network ports: no project can be reached.
pub const NETWORK_UNAVAILABLE: ErrorCode = error_code!("connections.network_unavailable");
/// A real project's connection cannot be tagged Local, which is the emulators' tag (CON-033,
/// SEC-051).
pub const LOCAL_IS_FOR_EMULATORS: ErrorCode = error_code!("connections.local_is_for_emulators");
/// A setting is out of its range: a colour other than 1 to 8 (CON-112), a request concurrency
/// of 0, an empty name. When one setting is refused, the fact `setting` names it by its
/// parameter (`name`, `colour`, `quota_project`, `default_database`, `request_concurrency`,
/// `group`, `order`), a fixed identifier; a refused combination of parameters has no such fact.
pub const SETTING_INVALID: ErrorCode = error_code!("connections.setting_invalid");

/// The refusal of the one setting `setting`, named by its parameter: a fixed identifier, never
/// the value given, so that the interface can say which of several changed settings was refused.
#[must_use]
pub fn setting_refused(setting: StaticText) -> Error {
    Error::new(Category::InvalidInput, SETTING_INVALID).with_fact(text!("setting"), setting)
}
/// The command does not apply to this kind of connection or credential.
pub const WRONG_KIND: ErrorCode = error_code!("connections.wrong_kind");
/// `connections.arrange` must name every connection exactly once.
pub const ARRANGEMENT_INCOMPLETE: ErrorCode = error_code!("connections.arrangement_incomplete");
/// A connection is given a Google account only while it has none (LOC-041): it has one.
pub const HAS_CREDENTIAL: ErrorCode = error_code!("connections.has_credential");
/// The account given to a connection cannot reach the connection's project, so it was not kept
/// (CON-101). The fact `reason` says why: `project_unknown`, `not_granted`, `refused` or `failed`.
pub const PROJECT_NOT_REACHED: ErrorCode = error_code!("connections.project_not_reached");
/// The connection cannot be used by this build yet, or has no credential to use.
pub const NOT_READY: ErrorCode = error_code!("connections.not_ready");

/// Text from outside FireCraft, cleaned for showing (SEC-128).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Shown {
    /// What a list, a heading or a message shows: control and format characters made
    /// visible, cut at 200 characters with an ellipsis.
    pub shown: String,
    /// The whole cleaned value, for the details.
    pub details: String,
    /// Whether `shown` was cut.
    pub cut: bool,
}

/// `duration` in whole minutes, rounded up: how long a decision that waits is shown to wait, so
/// that the interface says no more than it keeps (CON-080).
#[must_use]
pub fn whole_minutes(duration: std::time::Duration) -> u64 {
    const MINUTE_NANOS: u128 = 60_000_000_000;
    u64::try_from(duration.as_nanos().div_ceil(MINUTE_NANOS)).unwrap_or(u64::MAX)
}

impl Shown {
    /// `raw`, cleaned.
    #[must_use]
    pub fn of(raw: &str) -> Self {
        Self::from(OutsideText::clean(raw))
    }

    fn received(text: &ReceivedText) -> Self {
        Self::from(text.cleaned())
    }
}

impl From<OutsideText> for Shown {
    fn from(text: OutsideText) -> Self {
        Self {
            shown: text.shown().to_owned(),
            details: text.details().to_owned(),
            cut: text.was_cut(),
        }
    }
}

/// The environment tag (SEC-051).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Tag {
    /// Production.
    Production,
    /// Staging.
    Staging,
    /// Development.
    Development,
    /// Local: emulators only (CON-033).
    Local,
}

impl From<Environment> for Tag {
    fn from(environment: Environment) -> Self {
        match environment {
            Environment::Production => Self::Production,
            Environment::Staging => Self::Staging,
            Environment::Development => Self::Development,
            Environment::Local => Self::Local,
        }
    }
}

impl From<Tag> for Environment {
    fn from(tag: Tag) -> Self {
        match tag {
            Tag::Production => Self::Production,
            Tag::Staging => Self::Staging,
            Tag::Development => Self::Development,
            Tag::Local => Self::Local,
        }
    }
}

/// How a connection signs in (spec 005 section 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MethodName {
    /// A service account key.
    ServiceAccountKey,
    /// `gcloud`.
    Gcloud,
    /// A pasted token.
    PastedToken,
    /// Emulators.
    Emulator,
    /// A Google sign-in.
    GoogleSignIn,
}

impl From<Method> for MethodName {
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

/// The quota project of a connection's requests (CON-023).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum QuotaProject {
    /// The connection's own project, the default.
    ConnectionProject,
    /// Another project.
    Project {
        /// Its ID.
        project_id: String,
    },
    /// No `x-goog-user-project` header: a Google sign-in connection only (CON-023).
    None,
}

impl From<&UserProject> for QuotaProject {
    fn from(project: &UserProject) -> Self {
        match project {
            UserProject::ConnectionProject => Self::ConnectionProject,
            UserProject::Project(project_id) => Self::Project {
                project_id: project_id.clone(),
            },
            UserProject::NoHeader => Self::None,
        }
    }
}

/// How a read-only connection is kept from writing (SEC-008).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReadOnlyBy {
    /// The engine alone: the token's scopes allow writing, and the connection says so.
    EngineAlone,
    /// The engine, and for some services also the token's read-only scope (CON-013).
    ScopeAndEngine,
}

/// Why a connection needs its credential (CON-127, LOC-041).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CredentialNeed {
    /// A pasted-token connection whose token has not been given in this run (CON-028).
    PasteToken,
    /// The credential was kept for the session only, which ended (SEC-076).
    SessionEnded,
    /// The credential is not kept, or cannot be read (LOC-041, LOC-015).
    Missing,
}

/// The state of a connection whenever it is not ready (UX-360, CON-053, CON-127).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnectionState {
    /// Ready to use.
    Ready,
    /// Its credential stopped working (CON-053): the error's category and code say why, and the
    /// interface the next step.
    NeedsAttention {
        /// The category of the error.
        category: &'static str,
        /// The code of the error, such as `auth.token.invalid_grant`.
        code: &'static str,
        /// The step to offer, when the error names one: for a Google sign-in `sign_in_again` or
        /// `supply_client` (CON-130, CON-133); for a service account key `set_clock`,
        /// `set_clock_or_replace_key`, `replace_key_or_account` or `enable_or_replace_key`
        /// (CON-015, CON-053).
        next: Option<&'static str>,
        /// For a refusal the device's clock may have caused (`auth.token.clock_or_key`,
        /// `auth.token.clock_wrong`), the device's time when Google answered (CON-015); `None`
        /// for any other. On the wire, RFC 3339 in UTC.
        #[serde(serialize_with = "maybe_rfc3339")]
        #[schemars(with = "Option<String>")]
        device_time: Option<UtcTime>,
        /// Google's time, from its answer's `Date` header, where the answer carried one that
        /// could be read (CON-015, KC-270, KC-299); `None` otherwise. On the wire, RFC 3339 in
        /// UTC.
        #[serde(serialize_with = "maybe_rfc3339")]
        #[schemars(with = "Option<String>")]
        google_time: Option<UtcTime>,
    },
    /// Its credential must be supplied (`connections.set_credential`).
    CredentialNeeded {
        /// Why.
        reason: CredentialNeed,
    },
    /// This build cannot use it: `no_network`, `method_not_available` (a kind of connection
    /// this program cannot use, as `gcloud` in the web app), `credential_of_another_kind`.
    Unavailable {
        /// Why.
        reason: &'static str,
    },
}

/// A saved connection, as Home and the switcher show it (UX-360).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ConnectionView {
    /// Its ID.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The project ID, which is fixed (SEC-054).
    pub project_id: String,
    /// How it signs in.
    pub method: MethodName,
    /// The environment tag.
    pub environment: Tag,
    /// Whether it is read-only (SEC-050).
    pub read_only: bool,
    /// For a read-only connection, how it is kept from writing (SEC-008).
    pub read_only_by: Option<ReadOnlyBy>,
    /// The principal's address, cleaned; `None` while unknown (CON-021, CON-029).
    pub principal: Option<Shown>,
    /// The label typed for a pasted-token connection's principal (CON-029).
    pub principal_label: Option<String>,
    /// The credential's ID, shared by the connections that use it: the switcher groups by it
    /// (CON-108). For a pasted token it is the token's identity in this run (`pasted-` and a
    /// number), shared by the connections it was copied to (CON-109), and `None` until a token
    /// is given.
    pub credential: Option<String>,
    /// For a service account key held in this run whose file named its ID, the last four
    /// characters of that ID (`private_key_id`): they tell two keys of one service account apart
    /// in the switcher (CON-108). Never more of the ID, and nothing of the key. `None` for any
    /// other connection.
    pub key_ending: Option<String>,
    /// The quota project (CON-023).
    pub quota_project: QuotaProject,
    /// The user's group (CON-061).
    pub group: Option<String>,
    /// The place in the user's order (CON-061).
    pub position: u32,
    /// The colour, 1 to 8 (CON-112).
    pub colour: Option<u8>,
    /// The notes.
    pub notes: String,
    /// The Firestore database opened first.
    pub default_database: String,
    /// The request concurrency (ARC-044).
    pub request_concurrency: u8,
    /// Whether it counts documents by itself, which costs reads (FS-202).
    pub automatic_counts: bool,
    /// The state.
    pub state: ConnectionState,
    /// The last project listing of its credential no longer named its project (CON-110): the
    /// connection is marked, never removed.
    pub project_gone: bool,
    /// The last connection test in this run, `None` until one ends (UX-361). It is kept in
    /// memory only, and forgotten when the credential is replaced or the connection goes.
    pub last_test: Option<LastTest>,
    /// For a `gcloud` connection, its location and what its source learned (CON-021, CON-022);
    /// `None` for any other.
    pub gcloud: Option<super::gcloud::GcloudView>,
    /// For an emulator connection, each of its emulators and whether it runs (CON-034); empty
    /// for every other connection.
    pub emulators: Vec<super::emulators::EmulatorView>,
    /// When it was saved for the first time, by the engine's clock (SEC-009); `None` for a
    /// connection saved before this was kept. On the wire, RFC 3339 in UTC.
    #[serde(serialize_with = "maybe_rfc3339")]
    #[schemars(with = "Option<String>")]
    pub added: Option<UtcTime>,
    /// When it was last used, by a test or a listing (SEC-009); `None` if it never has been. Saved with the connection when it is added or tested,
    /// and at most once an hour while it is used, so a restart shows it to within the hour.
    #[serde(serialize_with = "maybe_rfc3339")]
    #[schemars(with = "Option<String>")]
    pub last_used: Option<UtcTime>,
    /// The project number, once it has been read (CON-040); `None` until then, and always for an
    /// emulator connection.
    pub project_number: Option<String>,
    /// The resources the user added by hand (CON-104) and those marked read-only (SEC-110), in
    /// the order of their kind and name, each with both marks.
    pub resources: Vec<ResourceView>,
    /// The instance hosts and bucket names its credential may reach (SEC-027), each with how it
    /// came there: an entry from a file reaches nothing until it is confirmed (SEC-065).
    pub resource_set: Vec<ResourceSetView>,
}

/// The kind of a resource of a connection (CON-042, SEC-110), as the parameters name it.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKindName {
    /// A Firestore database, by its ID.
    FirestoreDatabase,
    /// A Realtime Database instance, by its name.
    DatabaseInstance,
    /// A Cloud Storage bucket, by its name.
    Bucket,
}

impl From<ResourceKindName> for ResourceKind {
    fn from(kind: ResourceKindName) -> Self {
        match kind {
            ResourceKindName::FirestoreDatabase => Self::FirestoreDatabase,
            ResourceKindName::DatabaseInstance => Self::DatabaseInstance,
            ResourceKindName::Bucket => Self::Bucket,
        }
    }
}

impl From<ResourceKind> for ResourceKindName {
    fn from(kind: ResourceKind) -> Self {
        match kind {
            ResourceKind::FirestoreDatabase => Self::FirestoreDatabase,
            ResourceKind::DatabaseInstance => Self::DatabaseInstance,
            ResourceKind::Bucket => Self::Bucket,
        }
    }
}

/// A resource of a connection that the user added by hand or marked read-only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ResourceView {
    /// The kind.
    pub kind: ResourceKindName,
    /// The database ID, the instance's name or the bucket's name; cleaned when it is one that no
    /// resource can have (SEC-128).
    pub name: String,
    /// Added by hand (CON-104): listed beside the discovered ones with this mark.
    pub added_by_hand: bool,
    /// Marked read-only (SEC-110): its writes are refused.
    pub read_only: bool,
}

/// The kind of an entry of a resource set (SEC-027).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResourceSetKindName {
    /// A Realtime Database instance, by its host.
    DatabaseInstance,
    /// A bucket, by its name.
    Bucket,
}

/// How an entry came into a resource set (LOC-070).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResourceSetMark {
    /// Found by discovery.
    Discovered,
    /// Added and confirmed by the user (CON-042).
    Confirmed,
    /// From a settings file (SEC-065): it reaches nothing until discovery returns it or the user
    /// confirms it by name.
    FromFile,
}

/// An entry of a connection's resource set (SEC-027).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ResourceSetView {
    /// The kind.
    pub kind: ResourceSetKindName,
    /// The instance's host or the bucket's name.
    pub name: String,
    /// How it came there.
    pub mark: ResourceSetMark,
}

/// The resources of `record` that were added by hand or marked read-only, each once.
fn resources_of(record: &ConnectionRecord) -> Vec<ResourceView> {
    use std::collections::BTreeSet;
    // A file may have brought any number of them.
    let added: BTreeSet<&Resource> = record.added_resources.iter().collect();
    let read_only: BTreeSet<&Resource> = record.read_only_resources.iter().collect();
    added
        .union(&read_only)
        .map(|resource| ResourceView {
            kind: resource.kind.into(),
            name: super::texts::resource_shown(&resource.name),
            added_by_hand: added.contains(resource),
            read_only: read_only.contains(resource),
        })
        .collect()
}

/// The resource set of `record`, as it is kept.
fn resource_set_of(record: &ConnectionRecord) -> Vec<ResourceSetView> {
    record
        .resource_set
        .iter()
        .map(|entry| ResourceSetView {
            kind: match entry.kind {
                ResourceSetKind::DatabaseInstance => ResourceSetKindName::DatabaseInstance,
                ResourceSetKind::Bucket => ResourceSetKindName::Bucket,
            },
            name: entry.name.clone(),
            mark: match entry.mark {
                ResourceMark::Discovered => ResourceSetMark::Discovered,
                ResourceMark::Confirmed => ResourceSetMark::Confirmed,
                ResourceMark::FromFile => ResourceSetMark::FromFile,
            },
        })
        .collect()
}

/// `at`, when there is one, as RFC 3339 in UTC.
fn maybe_rfc3339<S: serde::Serializer>(
    at: &Option<UtcTime>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match at {
        Some(at) => serializer.collect_str(at),
        None => serializer.serialize_none(),
    }
}

/// The last connection test of a connection in this run (UX-361), as its overview shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LastTest {
    /// When the test ended, by the engine's clock. On the wire it is the time in UTC as
    /// RFC 3339 gives it: `YYYY-MM-DDTHH:MM:SS.mmmZ`.
    #[serde(serialize_with = "rfc3339")]
    #[schemars(with = "String")]
    pub at: UtcTime,
    /// What it found.
    pub test: TestReport,
}

/// `at` as RFC 3339, in UTC.
fn rfc3339<S: serde::Serializer>(at: &UtcTime, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(at)
}

/// The kind of credential of the record, as signing in and the probes know it.
pub(crate) const fn auth_kind(method: Method) -> Option<AuthKind> {
    match method {
        Method::ServiceAccountKey => Some(AuthKind::ServiceAccountKey),
        Method::Gcloud => Some(AuthKind::Gcloud),
        Method::PastedToken => Some(AuthKind::PastedToken),
        Method::GoogleSignIn => Some(AuthKind::GoogleSignIn),
        Method::Emulator => None,
    }
}

/// The same, as the clients know it.
pub(crate) const fn client_kind(method: Method) -> Option<firecraft_clients::CredentialKind> {
    match method {
        Method::ServiceAccountKey => Some(firecraft_clients::CredentialKind::ServiceAccount),
        Method::Gcloud => Some(firecraft_clients::CredentialKind::Gcloud),
        Method::PastedToken => Some(firecraft_clients::CredentialKind::PastedToken),
        Method::GoogleSignIn => Some(firecraft_clients::CredentialKind::GoogleSignIn),
        Method::Emulator => None,
    }
}

fn read_only_by(record: &ConnectionRecord) -> Option<ReadOnlyBy> {
    if !record.read_only {
        return None;
    }
    let kind = auth_kind(record.method)?;
    let by_scope = ScopeNeed::ALL
        .iter()
        .any(|need| read_only_enforcement(kind, *need) == ReadOnlyEnforcement::ScopeAndEngine);
    Some(if by_scope {
        ReadOnlyBy::ScopeAndEngine
    } else {
        ReadOnlyBy::EngineAlone
    })
}

/// The state of `held` in this run.
pub(crate) fn state(held: &Held, net: &Net, home: CredentialHome) -> ConnectionState {
    match held.holding {
        Holding::Missing => ConnectionState::CredentialNeeded {
            reason: match home {
                CredentialHome::Session | CredentialHome::Passphrase => {
                    CredentialNeed::SessionEnded
                }
                CredentialHome::Vault => CredentialNeed::Missing,
            },
        },
        Holding::Unavailable(reason) => ConnectionState::Unavailable {
            reason: reason.as_str(),
        },
        Holding::Pasted { token: None } => ConnectionState::CredentialNeeded {
            reason: CredentialNeed::PasteToken,
        },
        Holding::Emulator if net.network.is_none() => ConnectionState::Unavailable {
            reason: net.without_network.as_str(),
        },
        Holding::Emulator => ConnectionState::Ready,
        Holding::Pasted { token: Some(_) } | Holding::Source { .. } => {
            match net.needs_attention(&held.record.id, access(&held.record)) {
                // The signer no longer holds the key (the web app was loaded again, or the key
                // was released): the credential is supplied again, as after a session ended
                // (SEC-076, CON-127).
                Some(error) if error.code() == firecraft_ports::KEY_NOT_HELD => {
                    ConnectionState::CredentialNeeded {
                        reason: CredentialNeed::SessionEnded,
                    }
                }
                Some(error) => {
                    let (device_time, google_time) = clock_times(&error);
                    ConnectionState::NeedsAttention {
                        category: error.category().as_str(),
                        code: error.code().as_str(),
                        next: super::google::next_of(&error),
                        device_time,
                        google_time,
                    }
                }
                None => ConnectionState::Ready,
            }
        }
    }
}

/// The two times of a refusal the device's clock may have caused (CON-015): the device's when
/// the answer arrived, and Google's from the answer's `Date` where it could be read. Both are
/// `None` for any other error, which carries neither fact.
pub(crate) fn clock_times(error: &Error) -> (Option<UtcTime>, Option<UtcTime>) {
    let time = |name: &str| match error.fact(name)? {
        FactValue::Signed(millis) => Some(UtcTime::from_millis_since_epoch(millis)),
        FactValue::Unsigned(millis) => i64::try_from(millis)
            .ok()
            .map(UtcTime::from_millis_since_epoch),
        FactValue::Static(_) | FactValue::Declared(_) | FactValue::Flag(_) | FactValue::List(_) => {
            None
        }
    };
    (time("device_time_ms"), time("server_time_ms"))
}

/// `held` as the interface shows it.
pub(crate) fn view(held: &Held, net: &Net, home: CredentialHome) -> ConnectionView {
    let record = &held.record;
    ConnectionView {
        id: record.id.as_str().to_owned(),
        name: record.name.clone(),
        project_id: record.project_id.clone(),
        method: record.method.into(),
        environment: record.environment.into(),
        read_only: record.read_only,
        read_only_by: read_only_by(record),
        principal: record.principal.as_deref().map(Shown::of),
        principal_label: record.principal_label.clone(),
        credential: match held.holding {
            Holding::Pasted { token: Some(token) } => Some(token.shown()),
            _ => record.credential.as_ref().map(|id| id.as_str().to_owned()),
        },
        key_ending: match held.holding {
            Holding::Source { key: Some(key) } => Some(key.shown()),
            _ => None,
        },
        quota_project: (&record.user_project).into(),
        group: record.group.clone(),
        position: record.position,
        colour: record.colour,
        notes: record.notes.clone(),
        default_database: record.default_database.clone(),
        request_concurrency: record.request_concurrency,
        automatic_counts: record.automatic_counts,
        state: state(held, net, home),
        project_gone: held.project_gone,
        last_test: held.last_test.clone(),
        gcloud: super::gcloud::gcloud_view(
            held,
            net,
            net.needs_attention(&record.id, access(record)).as_ref(),
        ),
        emulators: net.emulators.views(record),
        added: record.added.map(UtcTime::from_millis_since_epoch),
        last_used: match (held.last_used, net.uses.last(&record.id)) {
            (Some(held), Some(seen)) if seen.millis_since_epoch() > held.millis_since_epoch() => {
                Some(seen)
            }
            (None, seen) => seen,
            (held, _) => held,
        },
        project_number: record
            .project_number
            .as_ref()
            .map(|number| number.as_str().to_owned()),
        resources: resources_of(record),
        resource_set: resource_set_of(record),
    }
}

/// A connection ID given as a parameter.
///
/// # Errors
///
/// [`ID_INVALID`] when it is not one.
pub(crate) fn parse_id(text: &str) -> Result<RecordId, firecraft_model::Error> {
    RecordId::parse(text).ok_or_else(|| {
        firecraft_model::Error::new(firecraft_model::Category::InvalidInput, ID_INVALID)
    })
}

/// Whether `text` is a project ID by the rule that every command which adds a connection keeps, so
/// that an interface says the same of what is typed before it is sent.
#[must_use]
pub fn is_project_id(text: &str) -> bool {
    ProjectId::parse(text).is_ok()
}

// ----- the connection test ---------------------------------------------------------------------

/// A service of the connection test (CON-002).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServiceName {
    /// Cloud Firestore.
    Firestore,
    /// Authentication.
    Authentication,
    /// Cloud Storage.
    CloudStorage,
    /// Realtime Database.
    RealtimeDatabase,
}

impl From<Service> for ServiceName {
    fn from(service: Service) -> Self {
        match service {
            Service::Firestore => Self::Firestore,
            Service::Authentication => Self::Authentication,
            Service::CloudStorage => Self::CloudStorage,
            Service::RealtimeDatabase => Self::RealtimeDatabase,
        }
    }
}

/// What one probe found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Reachable.
    Reachable,
    /// The Realtime Database instance listing works; reading data with this token is not known
    /// (CON-029), never denied.
    ListingWorksDataUnknown,
    /// Google refused the probe.
    Refused,
    /// The Google sign-in was not granted the scope the probe needs (CON-105): nothing was
    /// sent; the remedy is `grant_scope`.
    NotGranted,
    /// No usable answer.
    Failed,
}

/// What the user can do about a refusal (CON-103), as data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemedyReport {
    /// `grant_role`, `no_known_role` (a permission no table row names), `name_the_request`,
    /// `enable_service`, `grant_service_usage_consumer`, `grant_scope` or `nothing`.
    pub kind: &'static str,
    /// The smallest predefined role that grants what is missing (KC-173).
    pub role: Option<&'static str>,
    /// The link that enables the API, from the answer (KC-182).
    pub enable_link: Option<String>,
    /// A `gcloud` command to copy that would grant the role or enable the API; FireCraft never
    /// runs it. `None` when the principal is not known or a value does not pass its check.
    pub command: Option<String>,
    /// For a Google sign-in refused on its quota project, sending no header is offered first
    /// (CON-023).
    pub offer_no_header_first: bool,
}

/// One service's result (CON-002).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ServiceReport {
    /// The service.
    pub service: ServiceName,
    /// What its probe found.
    pub outcome: Outcome,
    /// The error's category, for a refusal or a failure.
    pub category: Option<&'static str>,
    /// The error's code.
    pub code: Option<&'static str>,
    /// The request refused, named when the answer names no permission (CON-103).
    pub request: Option<&'static str>,
    /// The missing permission, as the answer named it, cleaned (SEC-128).
    pub permission: Option<Shown>,
    /// The API to enable, as the answer named it, cleaned.
    pub api: Option<Shown>,
    /// The project the answer named, cleaned.
    pub project: Option<Shown>,
    /// What to do.
    pub remedy: Option<RemedyReport>,
    /// For a failure the device's clock may have caused (`auth.token.clock_wrong`,
    /// `auth.token.clock_or_key`), the device's time when Google answered (CON-015); `None`
    /// otherwise. On the wire, RFC 3339 in UTC.
    #[serde(serialize_with = "maybe_rfc3339")]
    #[schemars(with = "Option<String>")]
    pub device_time: Option<UtcTime>,
    /// Google's time, from its answer's `Date` header, where one could be read (CON-015,
    /// KC-270, KC-299); `None` otherwise. On the wire, RFC 3339 in UTC.
    #[serde(serialize_with = "maybe_rfc3339")]
    #[schemars(with = "Option<String>")]
    pub google_time: Option<UtcTime>,
}

/// The connection test's report (CON-002).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TestReport {
    /// Every service failed with "not found": Google does not know the project (CON-102).
    pub project_unknown: bool,
    /// One result per service, in the order of CON-002's table; empty for an emulator
    /// connection.
    pub services: Vec<ServiceReport>,
    /// For an emulator connection, one result per emulator, by the requests of the emulator
    /// probe table (CON-002, CON-034); empty for every other connection.
    pub emulators: Vec<super::emulators::EmulatorReport>,
}

/// What the report's commands are built for: the project, the quota project of a refusal of it
/// (CON-023), and the principal.
pub(crate) struct ReportFor<'a> {
    pub(crate) project: &'a str,
    pub(crate) quota_project: &'a str,
    pub(crate) principal: Option<&'a str>,
    pub(crate) google_sign_in: bool,
}

fn remedy_name(remedy: &Remedy) -> &'static str {
    match remedy {
        Remedy::GrantRole { .. } => "grant_role",
        Remedy::NoKnownRole => "no_known_role",
        Remedy::NameTheRequest => "name_the_request",
        Remedy::EnableService { .. } => "enable_service",
        Remedy::GrantServiceUsageConsumer => "grant_service_usage_consumer",
        Remedy::GrantScope => "grant_scope",
        Remedy::Nothing => "nothing",
    }
}

/// What to do about `refusal`, as data (CON-103).
pub(crate) fn remedy_report(
    refusal: &firecraft_clients::Refusal,
    target: &ReportFor<'_>,
) -> RemedyReport {
    let found = remedy(refusal);
    let role = match &found {
        Remedy::GrantRole { role } => Some(role.as_str()),
        Remedy::GrantServiceUsageConsumer => {
            Some(firecraft_clients::remedy::SERVICE_USAGE_CONSUMER.as_str())
        }
        _ => None,
    };
    let enable_link = match &found {
        Remedy::EnableService {
            link: Some(link), ..
        } => Some(link.as_str().to_owned()),
        _ => None,
    };
    let on = if matches!(found, Remedy::GrantServiceUsageConsumer) {
        target.quota_project
    } else {
        target.project
    };
    let copied = match (ProjectId::parse(on), target.principal.map(Principal::parse)) {
        (Ok(project), Some(Ok(principal))) => command(&found, &project, &principal),
        _ => None,
    };
    RemedyReport {
        kind: remedy_name(&found),
        role,
        enable_link,
        command: copied,
        offer_no_header_first: target.google_sign_in
            && matches!(found, Remedy::GrantServiceUsageConsumer),
    }
}

/// The report of `test`.
pub(crate) fn report(test: &ConnectionTest, target: &ReportFor<'_>) -> TestReport {
    let services = test
        .results()
        .iter()
        .map(|(service, result)| {
            let mut report = ServiceReport {
                service: (*service).into(),
                outcome: Outcome::Reachable,
                category: None,
                code: None,
                request: None,
                permission: None,
                api: None,
                project: None,
                remedy: None,
                device_time: None,
                google_time: None,
            };
            match result {
                ServiceResult::Reachable => {}
                ServiceResult::ListingWorksDataUnknown => {
                    report.outcome = Outcome::ListingWorksDataUnknown;
                }
                ServiceResult::Failed(error)
                    if error.code() == super::google::SCOPE_NOT_GRANTED =>
                {
                    report.outcome = Outcome::NotGranted;
                    report.category = Some(error.category().as_str());
                    report.code = Some(error.code().as_str());
                    report.remedy = Some(RemedyReport {
                        kind: remedy_name(&Remedy::GrantScope),
                        role: None,
                        enable_link: None,
                        command: None,
                        offer_no_header_first: false,
                    });
                }
                ServiceResult::Failed(error) => {
                    report.outcome = Outcome::Failed;
                    report.category = Some(error.category().as_str());
                    report.code = Some(error.code().as_str());
                    (report.device_time, report.google_time) = clock_times(error);
                }
                ServiceResult::Refused(refusal) => {
                    let error = refusal.error();
                    report.outcome = Outcome::Refused;
                    report.category = Some(error.category().as_str());
                    report.code = Some(error.code().as_str());
                    report.request = Some(refusal.request().name().as_str());
                    report.permission = refusal.permission().map(Shown::received);
                    report.api = refusal.service().map(Shown::received);
                    report.project = refusal.project().map(Shown::received);
                    report.remedy = Some(remedy_report(refusal, target));
                }
            }
            report
        })
        .collect();
    TestReport {
        project_unknown: test.project_unknown(),
        services,
        emulators: Vec::new(),
    }
}

/// The access a record's tokens are asked with, for a caller outside this module.
#[must_use]
pub(crate) const fn record_access(record: &ConnectionRecord) -> Access {
    access(record)
}
