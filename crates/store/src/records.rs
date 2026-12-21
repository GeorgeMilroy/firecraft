//! The records of the `connections` and `credentials` families (spec 004 section 2, LOC-068).
//!
//! A connection names its credential by the credential's ID and holds no secret: name, project
//! ID, method, environment tag, read-only flag, principal, quota project and emulator hosts. A
//! credential is one of the kinds M1 keeps: a service account key in the sealed form the `Signer`
//! adapter gave (CON-012), a Google sign-in with its refresh token (CON-135), or an OAuth client
//! with its secret (CON-129, CON-133). Every kind is declared here, so that no schema change is
//! needed when the packages that write the last two arrive.
//!
//! The plaintext of a record is its JSON text (LOC-068). Members are named in camel case, a
//! member this build does not know makes the record unreadable (LOC-015), and a byte string is
//! written as base64url without padding. A secret is written straight from and read straight
//! into a buffer that erases itself, and the whole plaintext of a credential is written into one
//! buffer allocated at its exact size ([`Credentials::encode`]), which the store erases once it
//! is sealed (SEC-005). No `Debug` form here shows a secret or an identifier (SEC-040, SEC-041).

use std::fmt;

use firecraft_auth::ServiceAccountKey;
use firecraft_auth::base64::{decode_url_safe, encode_url_safe};
use firecraft_model::secret::erase;
use firecraft_model::{Category, Error, SecretBytes, error_code};
use firecraft_ports::{Random, SealedSigningKey};
use serde::{Deserialize, Serialize, Serializer};

use crate::family::{CONNECTIONS, CREDENTIALS, Family, FamilySpec};
use crate::store::RecordKey;

/// The length of a record ID: a UUID as 36 characters of lower-case hexadecimal and hyphens.
const ID_LEN: usize = 36;

/// Where the hyphens of a UUID's text are.
const HYPHENS: [usize; 4] = [8, 13, 18, 23];

/// The ID of a connection or a credential: a UUID version 4 as its 36-character lower-case
/// hyphenated text (spec 004 section 2, LOC-045). It is the record's natural key. It is drawn
/// at random and names nothing of the user's, so its `Debug` form shows it.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub struct RecordId(String);

impl Serialize for RecordId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl RecordId {
    /// A new ID from 122 random bits of the `Random` port (RFC 9562 section 5.4).
    ///
    /// # Errors
    ///
    /// The port's error.
    pub fn new(random: &dyn Random) -> Result<Self, Error> {
        let mut bytes = [0_u8; 16];
        random.fill(&mut bytes)?;
        if let Some(version) = bytes.get_mut(6) {
            *version = (*version & 0x0f) | 0x40;
        }
        if let Some(variant) = bytes.get_mut(8) {
            *variant = (*variant & 0x3f) | 0x80;
        }
        let mut text = String::with_capacity(ID_LEN);
        for (index, byte) in bytes.iter().enumerate() {
            if matches!(index, 4 | 6 | 8 | 10) {
                text.push('-');
            }
            text.push_str(&format!("{byte:02x}"));
        }
        Ok(Self(text))
    }

    /// `text` as an ID, if it is a UUID version 4 in the form above.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        let shaped = bytes.len() == ID_LEN
            && bytes.iter().enumerate().all(|(at, byte)| {
                if HYPHENS.contains(&at) {
                    *byte == b'-'
                } else {
                    matches!(byte, b'0'..=b'9' | b'a'..=b'f')
                }
            });
        let version = bytes.get(14) == Some(&b'4');
        let variant = bytes
            .get(19)
            .is_some_and(|byte| matches!(byte, b'8' | b'9' | b'a' | b'b'));
        (shaped && version && variant).then(|| Self(text.to_owned()))
    }

    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The record's natural key: the bytes of the text (spec 004 section 2).
    #[must_use]
    pub fn record_key(&self) -> RecordKey {
        RecordKey::Natural(self.0.as_bytes().to_vec())
    }
}

impl fmt::Debug for RecordId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RecordId({})", self.0)
    }
}

impl TryFrom<String> for RecordId {
    type Error = Unreadable;

    fn try_from(text: String) -> Result<Self, Unreadable> {
        Self::parse(&text).ok_or(Unreadable("not a record ID"))
    }
}

/// Why a value of a record could not be read; the record is then unreadable (LOC-015).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreadable(&'static str);

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// A byte string that is a secret, in a record: written as base64url without padding (LOC-068)
/// from, and read into, a buffer that erases itself (SEC-005). It cannot be printed.
///
/// It serializes only while [`Credentials::encode`] writes a record's plaintext for the store to
/// seal (SEC-001). Anywhere else, such as a command's output, an event or a settings export that
/// came to hold a record, serializing it fails, and nothing of it is written. A log record and an
/// error cannot hold it at all: their facts take no type that holds a secret.
///
/// ```compile_fail
/// use firecraft_model::{Category, Error, SecretBytes, error_code, text};
/// use firecraft_store::records::Secret;
/// let secret = Secret::new(SecretBytes::new(b"synthetic".to_vec()));
/// let _ = Error::new(Category::Internal, error_code!("test.secret")).with_fact(text!("secret"), secret);
/// ```
#[derive(Deserialize)]
#[serde(try_from = "EncodedSecret")]
pub struct Secret(SecretBytes);

impl Secret {
    /// Wraps `bytes`.
    #[must_use]
    pub const fn new(bytes: SecretBytes) -> Self {
        Self(bytes)
    }

    /// The bytes.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        self.0.expose()
    }

    /// An explicit copy, in a buffer of its own that erases itself.
    #[must_use]
    pub fn duplicate(&self) -> Self {
        Self(self.0.duplicate())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

thread_local! {
    /// Whether this thread is inside [`ForSealing`]'s serialization: the one time a [`Secret`]
    /// writes its bytes.
    static SEALING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A credential record, written as the plaintext the store seals: the one value through which a
/// [`Secret`] serializes (SEC-001). Only [`Credentials::encode`] makes one.
struct ForSealing<'a>(&'a CredentialRecord);

/// Puts back what [`SEALING`] was when it is dropped, a panic included.
struct Restore(bool);

impl Drop for Restore {
    fn drop(&mut self) {
        SEALING.with(|sealing| sealing.set(self.0));
    }
}

impl Serialize for ForSealing<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let _restore = Restore(SEALING.with(|sealing| sealing.replace(true)));
        self.0.serialize(serializer)
    }
}

impl Serialize for Secret {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if !SEALING.with(std::cell::Cell::get) {
            return Err(serde::ser::Error::custom(
                "a secret is written only into a record the store seals",
            ));
        }
        let mut text = Vec::new();
        encode_url_safe(self.0.expose(), &mut text);
        let result = match std::str::from_utf8(&text) {
            Ok(encoded) => serializer.serialize_str(encoded),
            Err(_) => Err(serde::ser::Error::custom("base64url is ASCII")),
        };
        erase(&mut text);
        result
    }
}

/// The base64url text of a secret as a record holds it, erased when dropped.
#[derive(Deserialize)]
#[serde(transparent)]
struct EncodedSecret(String);

impl Drop for EncodedSecret {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        erase(&mut bytes);
    }
}

impl TryFrom<EncodedSecret> for Secret {
    type Error = Unreadable;

    fn try_from(encoded: EncodedSecret) -> Result<Self, Unreadable> {
        decode_url_safe(encoded.0.as_bytes())
            .map(Secret)
            .ok_or(Unreadable("not base64url without padding"))
    }
}

/// The environment tag of a connection (SEC-051).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Environment {
    /// Production.
    Production,
    /// Staging.
    Staging,
    /// Development.
    Development,
    /// Local: every emulator connection, and only those (CON-033).
    Local,
}

/// How a connection signs in (spec 005 section 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Method {
    /// A service account key (CON-010).
    ServiceAccountKey,
    /// The user's `gcloud` sign-in (CON-021); no secret is kept (SEC-010).
    Gcloud,
    /// A pasted token (CON-026); the token is never kept (CON-027).
    PastedToken,
    /// Emulators (CON-030); no credential.
    Emulator,
    /// A Google sign-in with the user's OAuth client (CON-080).
    GoogleSignIn,
}

/// The `x-goog-user-project` of a connection's requests (CON-023).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UserProject {
    /// The connection's own project, the default.
    ConnectionProject,
    /// Another project the user chose.
    Project(String),
    /// No header: only a Google sign-in connection may choose this (CON-023).
    NoHeader,
}

impl fmt::Debug for UserProject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ConnectionProject => "ConnectionProject",
            Self::Project(_) => "Project(<identifier>)",
            Self::NoHeader => "NoHeader",
        })
    }
}

/// An emulator a connection reaches (CON-031).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EmulatorService {
    /// The Emulator Hub.
    Hub,
    /// The Emulator UI.
    Ui,
    /// Cloud Firestore.
    Firestore,
    /// Authentication.
    Authentication,
    /// Cloud Storage.
    Storage,
    /// Realtime Database.
    Database,
}

/// The host and port of one emulator (CON-031, CON-121, CON-122).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EmulatorHost {
    /// Which emulator.
    pub service: EmulatorService,
    /// The host: a name, an IPv4 address or an IPv6 address in brackets.
    pub host: String,
    /// The port.
    pub port: u16,
    /// Whether it is reached over `https` (CON-122).
    pub https: bool,
}

impl fmt::Debug for EmulatorHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmulatorHost")
            .field("service", &self.service)
            .field("host", &"<host>")
            .field("port", &self.port)
            .field("https", &self.https)
            .finish()
    }
}

/// A record of the `connections` family (spec 004 section 2): identifiers only, never a secret.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionRecord {
    /// Its own ID, the record's natural key: the store finds a record by a keyed hash of its
    /// key (LOC-063), so a listing gives the ID only from here.
    pub id: RecordId,
    /// The name the user gave it.
    pub name: String,
    /// The project ID.
    pub project_id: String,
    /// How it signs in.
    pub method: Method,
    /// The environment tag (SEC-051).
    pub environment: Environment,
    /// Whether it is read-only (SEC-050).
    pub read_only: bool,
    /// The principal's e-mail address; `None` while it is unknown (CON-021, CON-029).
    pub principal: Option<String>,
    /// The credential it uses, by ID: for `gcloud` the confirmed location it runs (CON-125);
    /// `None` for a pasted token and emulators.
    pub credential: Option<RecordId>,
    /// The quota project of its requests (CON-023).
    pub user_project: UserProject,
    /// The emulators of an emulator connection; empty for any other.
    pub emulators: Vec<EmulatorHost>,
    /// The label the user typed for the principal of a pasted-token connection (CON-029). It
    /// names nothing Google confirmed: the principal stays unknown whatever it says (CON-101).
    pub principal_label: Option<String>,
    /// The user's group, one level deep (CON-061); `None` outside every group.
    pub group: Option<String>,
    /// The place in the user's order (CON-061): connections are listed by it, then by name.
    pub position: u32,
    /// The colour, one of the palette's eight tokens `connection.1` to `connection.8`
    /// (CON-112), by its number; `None` for none.
    pub colour: Option<u8>,
    /// The user's notes (spec 005 section 9).
    pub notes: String,
    /// The Firestore database opened first (spec 005 section 9).
    pub default_database: String,
    /// How many requests may run at once (ARC-044, spec 005 section 9).
    pub request_concurrency: u8,
    /// When it was saved for the first time, in milliseconds since the Unix epoch, by the
    /// engine's clock (SEC-009); `None` in a record written before it was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<i64>,
    /// When its credential was last used to send a request, in milliseconds since the Unix
    /// epoch, by the engine's clock (SEC-009): written when it is added or tested, and otherwise
    /// at most once an hour while it is used. `None` until then, and in a record written before
    /// it was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<i64>,
}

/// The default database of a new connection (spec 005 section 9).
pub const DEFAULT_DATABASE: &str = "(default)";

/// The request concurrency of a new connection (ARC-044, spec 005 section 9).
pub const DEFAULT_REQUEST_CONCURRENCY: u8 = 8;

impl ConnectionRecord {
    /// A connection with the settings of spec 005 section 9 at their defaults: not read-only,
    /// the connection's own project as quota project, no group, colour or notes, the default
    /// database and concurrency, and no emulator.
    #[must_use]
    pub fn new(
        id: RecordId,
        name: String,
        project_id: String,
        method: Method,
        environment: Environment,
        principal: Option<String>,
        credential: Option<RecordId>,
    ) -> Self {
        Self {
            id,
            name,
            project_id,
            method,
            environment,
            read_only: false,
            principal,
            credential,
            user_project: UserProject::ConnectionProject,
            emulators: Vec::new(),
            principal_label: None,
            group: None,
            position: 0,
            colour: None,
            notes: String::new(),
            default_database: String::from(DEFAULT_DATABASE),
            request_concurrency: DEFAULT_REQUEST_CONCURRENCY,
            added: None,
            last_used: None,
        }
    }
}

impl fmt::Debug for ConnectionRecord {
    // A name, a project ID and an address are identifiers, kept out of `Debug` (SEC-041).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionRecord")
            .field("id", &self.id)
            .field("name", &"<name>")
            .field("project_id", &"<identifier>")
            .field("method", &self.method)
            .field("environment", &self.environment)
            .field("read_only", &self.read_only)
            .field(
                "principal",
                &self.principal.as_ref().map(|_| "<identifier>"),
            )
            .field("credential", &self.credential)
            .field("user_project", &self.user_project)
            .field("emulators", &self.emulators)
            .field(
                "principal_label",
                &self.principal_label.as_ref().map(|_| "<label>"),
            )
            .field("group", &self.group.as_ref().map(|_| "<name>"))
            .field("position", &self.position)
            .field("colour", &self.colour)
            .field("notes", &"<notes>")
            .field("default_database", &"<identifier>")
            .field("request_concurrency", &self.request_concurrency)
            .field("added", &self.added)
            .field("last_used", &self.last_used)
            .finish()
    }
}

/// A service account key, as a connection keeps it (CON-010, CON-012): the account, the key's ID
/// when the file named one, and the key in the sealed form the `Signer` adapter gave. On desktop
/// that form holds the key itself, so the record is sealed by the store under the credentials
/// family's key (ADR-0005). The PEM text is never kept.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServiceAccountKeyRecord {
    /// `client_email`: the principal.
    pub client_email: String,
    /// `project_id`: the project the key file named (CON-014).
    pub project_id: String,
    /// `private_key_id`, when the file named one.
    pub key_id: Option<String>,
    /// The key in the `Signer` adapter's sealed form (ARC-023, ADR-0005). On desktop that form is
    /// the key's PKCS #8 DER itself (ADR-0014), kept only under this record's seal. On the web it
    /// names the key object the `Signer` adapter holds, which script cannot read; the key's bytes
    /// are not in it.
    pub sealed_key: Secret,
}

impl ServiceAccountKeyRecord {
    /// The sealed key, as the `Signer` port takes it: a copy that erases itself when dropped.
    #[must_use]
    pub fn signing_key(&self) -> SealedSigningKey {
        SealedSigningKey::from_bytes(self.sealed_key.expose().to_vec())
    }

    /// The key as sign-in uses it.
    #[must_use]
    pub fn key(&self) -> ServiceAccountKey {
        ServiceAccountKey::from_parts(
            self.client_email.clone(),
            self.project_id.clone(),
            self.key_id.clone(),
            self.signing_key(),
        )
    }

    /// The record of a key sign-in imported (CON-012).
    #[must_use]
    pub fn of(key: &ServiceAccountKey) -> Self {
        Self {
            client_email: key.client_email().to_owned(),
            project_id: key.project_id().to_owned(),
            key_id: key.key_id().map(str::to_owned),
            sealed_key: Secret::new(SecretBytes::new(key.sealed().as_bytes().to_vec())),
        }
    }
}

/// A Google sign-in (CON-131, CON-135): its refresh token, the OAuth client it was issued to,
/// the account's `sub` and e-mail address, and the scopes granted.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GoogleSignInRecord {
    /// Its own ID, the record's natural key: a signed-in account is listed whether or not a
    /// connection names it (CON-132), and a listing gives the ID only from here (LOC-063).
    pub id: RecordId,
    /// The OAuth client it was issued to, by the ID of its credential record (CON-133).
    pub client: RecordId,
    /// That client's client ID, so that a client supplied again for this sign-in can be checked
    /// to be the same one when the client's own record is gone (CON-133). Empty in a record
    /// written before it was kept.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_id: String,
    /// The account's `sub`, which identifies it (KC-375).
    pub sub: String,
    /// The account's e-mail address, which names it and can change (KC-375).
    pub email: String,
    /// The scopes granted (CON-105).
    pub scopes: Vec<String>,
    /// The refresh token.
    pub refresh_token: Secret,
}

/// An OAuth client the user supplied (CON-129, CON-133).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OAuthClientRecord {
    /// Its own ID, the record's natural key: clients are listed by themselves (CON-133).
    pub id: RecordId,
    /// The name the user gave it.
    pub name: String,
    /// The client ID.
    pub client_id: String,
    /// The client secret, kept like a refresh token (CON-129).
    pub client_secret: Secret,
}

/// The location of `gcloud` the user confirmed, as the connections that run it remember it on
/// this device (CON-125, SEC-011, SEC-126). It holds no credential of `gcloud` (SEC-010): only
/// the path the user confirmed, the real path it resolved to, and the file's fingerprint, which
/// must still match before each run. It is kept with the credentials because, like them, it is
/// device-local: never written to a settings file, never set by an import (LOC-045), cleared
/// with the credentials and with all data (LOC-042, SEC-092), and removed with the last
/// connection that names it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GcloudLocationRecord {
    /// Its own ID, the record's natural key.
    pub id: RecordId,
    /// The location whose full path the user confirmed.
    pub location: String,
    /// The real path it resolved to when it was confirmed.
    pub real_path: String,
    /// The file's owner, where the system gives one.
    pub owner: Option<u32>,
    /// The file's mode, or its attributes on Windows.
    pub mode: u32,
    /// The file's size in bytes.
    pub size: u64,
    /// The file's modification time, in nanoseconds since 1970, as decimal text: a JSON number
    /// would not hold every value.
    pub modified: Option<String>,
}

impl fmt::Debug for GcloudLocationRecord {
    // A path of the user's machine is kept out of `Debug` (SEC-041).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GcloudLocationRecord")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// A record of the `credentials` family (spec 004 section 2).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CredentialRecord {
    /// A service account key.
    ServiceAccountKey(ServiceAccountKeyRecord),
    /// A Google sign-in.
    GoogleSignIn(GoogleSignInRecord),
    /// An OAuth client.
    OAuthClient(OAuthClientRecord),
    /// The confirmed location of `gcloud`, which is no credential (SEC-010) but is kept, like
    /// one, on this device only (CON-125).
    GcloudLocation(GcloudLocationRecord),
}

impl CredentialRecord {
    /// Whether removing the last connection that uses this credential deletes it with the
    /// connection (CON-054, SEC-007). A Google sign-in stays until the account is signed out
    /// (CON-132), and an OAuth client until the user removes it (spec 004 section 2); neither is
    /// deleted with a connection. The confirmed location of `gcloud` goes with its last
    /// connection, as a key does.
    #[must_use]
    pub const fn goes_with_its_last_connection(&self) -> bool {
        matches!(self, Self::ServiceAccountKey(_) | Self::GcloudLocation(_))
    }

    /// An explicit copy, every secret in a buffer of its own.
    #[must_use]
    pub fn duplicate(&self) -> Self {
        match self {
            Self::ServiceAccountKey(key) => Self::ServiceAccountKey(ServiceAccountKeyRecord {
                client_email: key.client_email.clone(),
                project_id: key.project_id.clone(),
                key_id: key.key_id.clone(),
                sealed_key: key.sealed_key.duplicate(),
            }),
            Self::GoogleSignIn(sign_in) => Self::GoogleSignIn(GoogleSignInRecord {
                id: sign_in.id.clone(),
                client: sign_in.client.clone(),
                client_id: sign_in.client_id.clone(),
                sub: sign_in.sub.clone(),
                email: sign_in.email.clone(),
                scopes: sign_in.scopes.clone(),
                refresh_token: sign_in.refresh_token.duplicate(),
            }),
            Self::OAuthClient(client) => Self::OAuthClient(OAuthClientRecord {
                id: client.id.clone(),
                name: client.name.clone(),
                client_id: client.client_id.clone(),
                client_secret: client.client_secret.duplicate(),
            }),
            Self::GcloudLocation(location) => Self::GcloudLocation(location.clone()),
        }
    }
}

impl fmt::Debug for CredentialRecord {
    // Neither a secret nor an identifier: only the kind and, for a sign-in, how many scopes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ServiceAccountKey(_) => f.write_str("ServiceAccountKey(<redacted>)"),
            Self::GoogleSignIn(sign_in) => write!(
                f,
                "GoogleSignIn(<redacted>, {} scopes)",
                sign_in.scopes.len()
            ),
            Self::OAuthClient(_) => f.write_str("OAuthClient(<redacted>)"),
            Self::GcloudLocation(_) => f.write_str("GcloudLocation(<redacted>)"),
        }
    }
}

/// The `connections` family.
#[derive(Debug)]
pub enum Connections {}

impl Family for Connections {
    const SPEC: FamilySpec = CONNECTIONS;
    type Record = ConnectionRecord;
}

/// The `credentials` family.
#[derive(Debug)]
pub enum Credentials {}

/// Counts the bytes written to it, so that a credential's plaintext is written into a buffer of
/// its exact size and never into one that grows and leaves a copy behind.
struct Measure(usize);

impl std::io::Write for Measure {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn not_encodable() -> Error {
    Error::new(
        Category::Internal,
        error_code!("store.record.not_encodable"),
    )
}

impl Family for Credentials {
    const SPEC: FamilySpec = CREDENTIALS;
    type Record = CredentialRecord;

    /// The JSON text, written once to learn its length and once into a buffer of that size
    /// (SEC-005).
    fn encode(record: &CredentialRecord) -> Result<Vec<u8>, Error> {
        let record = ForSealing(record);
        let mut measure = Measure(0);
        serde_json::to_writer(&mut measure, &record).map_err(|_| not_encodable())?;
        let mut plaintext = Vec::with_capacity(measure.0);
        if serde_json::to_writer(&mut plaintext, &record).is_err() || plaintext.len() != measure.0 {
            erase(&mut plaintext);
            return Err(not_encodable());
        }
        Ok(plaintext)
    }
}

#[cfg(test)]
pub(crate) mod tests;
