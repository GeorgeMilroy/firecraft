//! The scope of a request made with a connection's credential (SEC-027): what [`admit`] lets it
//! reach.
//!
//! A connection's credential reaches its own project and nothing else. The token client attaches
//! the connection's [`ResourceScope`] to a request in the same step as the credential, so no
//! credentialed request leaves without it, and every `HttpClient` judges it in [`admit`], before
//! a name is looked up, for the first send and for every redirect hop that still carries the
//! credential. A hop to another origin keeps the scope but no credential, since SEC-023 drops
//! every credential header there: it is then no longer a request made with the connection's
//! credential, and is judged as any other request. The rules, by the host the URL names (each
//! host as the URL parser normalized it):
//!
//! - **Cloud Firestore** (`firestore.googleapis.com`): the path MUST name a project, the segment
//!   after the first `projects` segment, and it MUST be the connection's project ID or, once the
//!   connection knows it (CON-040), its project number. A Firestore path that names no project is
//!   refused too: it cannot be shown to be the connection's.
//! - **A Realtime Database instance** (a host under `firebaseio.com` or `firebasedatabase.app`):
//!   the host MUST be one of the scope's instance hosts, and a query parameter `ns`, by which a
//!   request can name another database than its host does, MUST name the host's own instance,
//!   its first label.
//! - **Cloud Storage** (`storage.googleapis.com`): the path MUST name a bucket in the JSON API's
//!   form (`/storage/v1/b/{bucket}`, with `/upload` or `/download` before it), and every bucket
//!   the path names MUST be one of the scope's buckets: the one it begins with and the
//!   destination of a copy or a rewrite (`…/o/{object}/copyTo/b/{bucket}/o/{object}`); any
//!   other path is refused.
//! - **Cloud Storage for Firebase** (`firebasestorage.googleapis.com`): `/v0/b/{bucket}` names a
//!   bucket, which MUST be one of the scope's; a path under `/{version}/projects/{project}` is
//!   judged by the project rule, and the bucket after its `buckets` segment, when it names one, by
//!   the bucket rule; any other path is refused.
//! - **Realtime Database management** (`firebasedatabase.googleapis.com`): the project rule, and
//!   an instance the path names after its `instances` segment MUST be the instance of one of the
//!   scope's instance hosts, its first label. A project named by a number is refused while the
//!   connection does not know its number, with one exception that a caller must ask for: the
//!   scope of the connection test ([`ResourceScope::learning_number`]), which reads the number
//!   from the project's own `projects.get` and lists the instances by it in one run (KC-012),
//!   admits a number in the instance listing, and in no other request.
//! - **Every other host** (Firebase Management, Identity Toolkit, the token endpoint): a path
//!   that names a project MUST name the connection's, as above. Their requests name no
//!   database, instance or bucket.
//!
//! A scope with no project, [`ResourceScope::account`], is that of a listing made before any
//! project is chosen (CON-024): it admits only a request that names no project, instance or
//! bucket. A request to a real project that carries a credential and no scope at all is judged
//! by that scope, so that a credential attached outside the token client reaches no resource.
//!
//! **No segment hides another.** A server, or a proxy before it, may read `projects%2Fother` as
//! two segments and `%5C` as a separator, so a segment that holds a slash, a backslash or a dot
//! segment once decoded is refused on every host, wherever the path can name a project, an
//! instance or a bucket. What follows cannot name one where a name is free text: the document
//! path after `…/databases/{database}/documents`, and the object of a Cloud Storage path after
//! its `o` segment. There an encoded slash is part of a name, and passes. A Realtime Database
//! instance is named by its host, and its paths are keys.
//!
//! Segments are compared as the server reads them: percent-decoded, then exactly, so neither a
//! percent-encoded nor a case variant of another project's ID slips through, and a segment that
//! does not decode to UTF-8 is refused. The `projects` segment itself is found in any letter case
//! and however it is encoded, so that a spelling of it cannot hide the project that follows.
//!
//! [`admit`]: super::admit

use std::collections::BTreeSet;
use std::fmt;

use firecraft_model::{Category, Error, ErrorCode, error_code};
use url::Url;

/// A request names a project that is not the connection's, or names none where it must
/// (SEC-027).
pub const PROJECT_OUTSIDE_SCOPE: ErrorCode = error_code!("http.project_outside_scope");

/// A request names a Realtime Database instance host outside the connection's resource set
/// (SEC-027).
pub const INSTANCE_OUTSIDE_SCOPE: ErrorCode = error_code!("http.instance_outside_scope");

/// A request names a bucket outside the connection's resource set, or names none where it must
/// (SEC-027).
pub const BUCKET_OUTSIDE_SCOPE: ErrorCode = error_code!("http.bucket_outside_scope");

/// Cloud Firestore.
const FIRESTORE_HOST: &str = "firestore.googleapis.com";
/// The Cloud Storage JSON API.
const STORAGE_HOST: &str = "storage.googleapis.com";
/// Cloud Storage for Firebase.
const FIREBASE_STORAGE_HOST: &str = "firebasestorage.googleapis.com";
/// Realtime Database management: the instance listing, which names the project by number.
const DATABASE_MANAGEMENT_HOST: &str = "firebasedatabase.googleapis.com";
/// The suffixes of a Realtime Database instance's host.
const INSTANCE_SUFFIXES: [&str; 2] = [".firebaseio.com", ".firebasedatabase.app"];

/// What a request made with a connection's credential may reach (SEC-027): the connection's
/// project, by ID and, once known, by number, and its resource set, the instance hosts and the
/// bucket names its credential may reach. See the [module](self) for the rules.
#[derive(Clone, PartialEq, Eq)]
pub struct ResourceScope {
    project: Option<Project>,
    instance_hosts: BTreeSet<String>,
    buckets: BTreeSet<String>,
    /// Whether the instance listing may name the project by a number not yet known.
    learning_number: bool,
}

#[derive(Clone, PartialEq, Eq)]
struct Project {
    id: String,
    number: Option<String>,
}

/// Whether a numeric project segment is admitted while the connection does not know its number.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WhileUnknown {
    RefuseNumber,
    AdmitNumber,
}

impl ResourceScope {
    /// The scope of a listing made before any project is chosen (CON-024): it admits only a
    /// request that names no project, instance or bucket.
    #[must_use]
    pub const fn account() -> Self {
        Self {
            project: None,
            instance_hosts: BTreeSet::new(),
            buckets: BTreeSet::new(),
            learning_number: false,
        }
    }

    /// The scope of a connection to the project `id`, with no number and an empty resource set.
    #[must_use]
    pub fn project(id: impl Into<String>) -> Self {
        Self {
            project: Some(Project {
                id: id.into(),
                number: None,
            }),
            instance_hosts: BTreeSet::new(),
            buckets: BTreeSet::new(),
            learning_number: false,
        }
    }

    /// The same scope for the connection test, which reads the project's number from the
    /// project's own `projects.get` and lists its Realtime Database instances by it in one run
    /// (KC-012, CON-040), before the connection holds the number: while none is known, the
    /// instance listing of the management host, and no other request, may name the project by
    /// a number. Every other caller's scope refuses a number it does not know.
    #[must_use]
    pub const fn learning_number(mut self) -> Self {
        self.learning_number = true;
        self
    }

    /// The same scope, the project also known by `number` (CON-040). An account's scope names no
    /// project, and stays as it is.
    #[must_use]
    pub fn with_number(mut self, number: impl Into<String>) -> Self {
        if let Some(project) = &mut self.project {
            project.number = Some(number.into());
        }
        self
    }

    /// The same scope, with the Realtime Database instance at `host` in its resource set. The
    /// host is compared in lower case, as the URL parser gives it.
    #[must_use]
    pub fn with_instance_host(mut self, host: &str) -> Self {
        self.instance_hosts.insert(host.to_ascii_lowercase());
        self
    }

    /// The same scope, with the bucket `name` in its resource set. Names are compared exactly.
    #[must_use]
    pub fn with_bucket(mut self, name: impl Into<String>) -> Self {
        self.buckets.insert(name.into());
        self
    }

    /// Whether the scope names a project: false for an account's scope.
    #[must_use]
    pub const fn names_project(&self) -> bool {
        self.project.is_some()
    }

    /// Judges `url` by the rules of the [module](self).
    ///
    /// # Errors
    ///
    /// `InvalidInput` with [`PROJECT_OUTSIDE_SCOPE`], [`INSTANCE_OUTSIDE_SCOPE`] or
    /// [`BUCKET_OUTSIDE_SCOPE`]; neither the URL nor any part of it is in the error.
    pub fn check(&self, url: &Url) -> Result<(), Error> {
        let host = url.host_str().unwrap_or_default();
        let segments: Vec<&str> = url
            .path_segments()
            .map(Iterator::collect)
            .unwrap_or_default();
        if INSTANCE_SUFFIXES
            .iter()
            .any(|suffix| host.ends_with(suffix))
        {
            return if self.instance_hosts.contains(host) && names_own_namespace(url, host) {
                Ok(())
            } else {
                Err(refused(INSTANCE_OUTSIDE_SCOPE))
            };
        }
        match host {
            // The two have rules of their own for an object's name.
            STORAGE_HOST | FIREBASE_STORAGE_HOST => {}
            FIRESTORE_HOST => plain(&decode_all(&segments)?, document_path)?,
            _ => plain(&decode_all(&segments)?, |_| None)?,
        }
        match host {
            FIRESTORE_HOST => self.project_rule(&segments, true, WhileUnknown::RefuseNumber),
            STORAGE_HOST => storage_buckets(&segments)?
                .into_iter()
                .try_for_each(|bucket| self.bucket_rule(bucket)),
            FIREBASE_STORAGE_HOST => self.firebase_storage_rule(&segments),
            DATABASE_MANAGEMENT_HOST => {
                let while_unknown = if self.learning_number && is_instance_listing(&segments) {
                    WhileUnknown::AdmitNumber
                } else {
                    WhileUnknown::RefuseNumber
                };
                self.project_rule(&segments, false, while_unknown)?;
                self.managed_instance_rule(&segments)
            }
            _ => self.project_rule(&segments, false, WhileUnknown::RefuseNumber),
        }
    }

    /// The project rule: the project a path names, if it names one, is the connection's.
    fn project_rule(
        &self,
        segments: &[&str],
        required: bool,
        while_unknown: WhileUnknown,
    ) -> Result<(), Error> {
        match named_project(segments)? {
            None if required => Err(refused(PROJECT_OUTSIDE_SCOPE)),
            None => Ok(()),
            Some(named) => {
                if self.is_own_project(&named, while_unknown) {
                    Ok(())
                } else {
                    Err(refused(PROJECT_OUTSIDE_SCOPE))
                }
            }
        }
    }

    fn is_own_project(&self, named: &str, while_unknown: WhileUnknown) -> bool {
        let Some(project) = &self.project else {
            return false;
        };
        if named == project.id {
            return true;
        }
        match &project.number {
            Some(number) => named == number,
            None => {
                while_unknown == WhileUnknown::AdmitNumber
                    && !named.is_empty()
                    && named.bytes().all(|byte| byte.is_ascii_digit())
            }
        }
    }

    fn bucket_rule(&self, bucket: String) -> Result<(), Error> {
        if self.buckets.contains(&bucket) {
            Ok(())
        } else {
            Err(refused(BUCKET_OUTSIDE_SCOPE))
        }
    }

    /// The instance a Realtime Database management path names after its `instances` segment,
    /// when it names one, is the instance of one of the scope's hosts: its first label. A custom
    /// method follows the name after a colon, which an instance's name never holds.
    fn managed_instance_rule(&self, segments: &[&str]) -> Result<(), Error> {
        let decoded = decode_all(segments).map_err(|_| refused(INSTANCE_OUTSIDE_SCOPE))?;
        let Some(at) = decoded
            .iter()
            .position(|segment| segment.eq_ignore_ascii_case("instances"))
        else {
            return Ok(());
        };
        let Some(named) = decoded.get(at.saturating_add(1)) else {
            return Ok(());
        };
        let name = named.split(':').next().unwrap_or_default();
        let own = self
            .instance_hosts
            .iter()
            .any(|host| first_label(host).eq_ignore_ascii_case(name));
        if own {
            Ok(())
        } else {
            Err(refused(INSTANCE_OUTSIDE_SCOPE))
        }
    }

    /// `/v0/b/{bucket}/…` by the bucket rule; `/{version}/projects/{project}/…` by the project
    /// rule, and its `buckets/{bucket}`, when it names one, by the bucket rule.
    fn firebase_storage_rule(&self, segments: &[&str]) -> Result<(), Error> {
        let decoded = decode_all(segments)?;
        if let [version, b, bucket, ..] = decoded.as_slice()
            && version == "v0"
            && b == "b"
        {
            // `/v0/b/{bucket}/o/{object}`: the object's name is free text.
            plain(&decoded, |decoded| {
                (decoded.get(3).is_some_and(|o| o == "o")).then_some(4..5)
            })
            .map_err(|_| refused(BUCKET_OUTSIDE_SCOPE))?;
            return self.bucket_rule(bucket.clone());
        }
        plain(&decoded, |_| None)?;
        self.project_rule(segments, true, WhileUnknown::RefuseNumber)?;
        let after_project = decoded
            .iter()
            .position(|segment| segment.eq_ignore_ascii_case("projects"))
            .map_or(decoded.len(), |at| at.saturating_add(2));
        let rest = decoded.get(after_project..).unwrap_or_default();
        if let [buckets, bucket, ..] = rest
            && buckets.eq_ignore_ascii_case("buckets")
        {
            // A custom method follows the name after a colon (`…/buckets/{bucket}:addFirebase`),
            // which a bucket's name never holds.
            let name = bucket.split(':').next().unwrap_or_default();
            return self.bucket_rule(name.to_owned());
        }
        Ok(())
    }
}

/// Shows how much the scope holds, never what: a project, a host and a bucket name are
/// identifiers (SEC-041).
impl fmt::Debug for ResourceScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResourceScope")
            .field("project", &self.project.as_ref().map(|_| "<identifier>"))
            .field(
                "number",
                &self
                    .project
                    .as_ref()
                    .and_then(|project| project.number.as_ref())
                    .map(|_| "<identifier>"),
            )
            .field("instance_hosts", &self.instance_hosts.len())
            .field("buckets", &self.buckets.len())
            .finish()
    }
}

fn refused(code: ErrorCode) -> Error {
    Error::new(Category::InvalidInput, code)
}

/// The project a path names: the segment after its first `projects` segment, decoded; `None`
/// when it names none.
fn named_project(segments: &[&str]) -> Result<Option<String>, Error> {
    for (at, segment) in segments.iter().enumerate() {
        let decoded = decode(segment).ok_or_else(|| refused(PROJECT_OUTSIDE_SCOPE))?;
        if decoded.eq_ignore_ascii_case("projects") {
            return match segments.get(at.saturating_add(1)) {
                Some(next) => decode(next)
                    .map(Some)
                    .ok_or_else(|| refused(PROJECT_OUTSIDE_SCOPE)),
                None => Ok(None),
            };
        }
    }
    Ok(None)
}

/// Whether a path is the instance listing of the Realtime Database management API (KC-012):
/// `/{version}/projects/{project}/locations/{location}/instances`, with nothing after it.
fn is_instance_listing(segments: &[&str]) -> bool {
    let Ok(decoded) = decode_all(segments) else {
        return false;
    };
    matches!(
        decoded.as_slice(),
        [_, projects, _, locations, _, instances]
            if projects == "projects" && locations == "locations" && instances == "instances"
    )
}

/// The first label of a host: the instance a Realtime Database host names.
fn first_label(host: &str) -> &str {
    host.split('.').next().unwrap_or_default()
}

/// Whether a request to the instance host `host` names no other database by a query parameter
/// `ns` than the host itself names. The name of the parameter is compared after
/// percent-decoding and in any letter case, and every `ns` the query holds is judged.
fn names_own_namespace(url: &Url, host: &str) -> bool {
    let own = first_label(host);
    url.query_pairs()
        .filter(|(name, _)| name.eq_ignore_ascii_case("ns"))
        .all(|(_, value)| value.eq_ignore_ascii_case(own))
}

/// Whether a decoded segment can be read as more than one, or as a step up the path.
fn is_disguised(segment: &str) -> bool {
    segment.contains(['/', '\\']) || matches!(segment, "." | "..")
}

/// Refuses a path in which a segment outside the range `free` gives can be read as more than one
/// ([module](self)).
fn plain(
    decoded: &[String],
    free: impl FnOnce(&[String]) -> Option<std::ops::Range<usize>>,
) -> Result<(), Error> {
    let free = free(decoded).unwrap_or(0..0);
    let disguised = decoded
        .iter()
        .enumerate()
        .any(|(at, segment)| !free.contains(&at) && is_disguised(segment));
    if disguised {
        Err(refused(PROJECT_OUTSIDE_SCOPE))
    } else {
        Ok(())
    }
}

/// Where the document path of a Cloud Firestore path is: what follows
/// `/{version}/projects/{project}/databases/{database}/documents`.
fn document_path(decoded: &[String]) -> Option<std::ops::Range<usize>> {
    matches!(
        decoded,
        [_, projects, _, databases, _, documents, ..]
            if projects == "projects" && databases == "databases" && documents == "documents"
    )
    .then_some(6..usize::MAX)
}

/// Every bucket a Cloud Storage JSON API path names: the one after `/storage/v1/b`, or the same
/// after `/upload` or `/download`, and each bucket named again further on, after the object, as
/// the destination of a copy or a rewrite is (`…/o/{object}/copyTo/b/{bucket}/o/{object}`). An
/// object's name is one segment, so a `b` segment after it can only introduce a bucket.
fn storage_buckets(segments: &[&str]) -> Result<Vec<String>, Error> {
    let decoded = decode_all(segments).map_err(|_| refused(BUCKET_OUTSIDE_SCOPE))?;
    let rest = match decoded.first().map(String::as_str) {
        Some("upload" | "download") => decoded.get(1..).unwrap_or_default(),
        _ => decoded.as_slice(),
    };
    let [storage, version, b, bucket, tail @ ..] = rest else {
        return Err(refused(BUCKET_OUTSIDE_SCOPE));
    };
    if storage != "storage" || b != "b" {
        return Err(refused(BUCKET_OUTSIDE_SCOPE));
    }
    // The name of an object is free text; the position of each is found as the buckets are.
    let mut named_plainly = !is_disguised(version)
        && !is_disguised(bucket)
        && !tail.first().is_some_and(|o| is_disguised(o));
    let mut buckets = vec![bucket.clone()];
    // `tail` is `o`, the object's name, and what follows it. A `b` there introduces a bucket,
    // and an `o` after that bucket an object, whose name is passed over: it may be `b` itself.
    let after_object = tail.get(2..).unwrap_or_default();
    let mut at = 0_usize;
    while let Some(segment) = after_object.get(at) {
        at = at.saturating_add(1);
        named_plainly = named_plainly && !is_disguised(segment);
        if segment != "b" {
            continue;
        }
        let Some(named) = after_object.get(at) else {
            return Err(refused(BUCKET_OUTSIDE_SCOPE));
        };
        named_plainly = named_plainly && !is_disguised(named);
        buckets.push(named.clone());
        at = at.saturating_add(1);
        if after_object.get(at).is_some_and(|next| next == "o") {
            at = at.saturating_add(2);
        }
    }
    if named_plainly {
        Ok(buckets)
    } else {
        Err(refused(BUCKET_OUTSIDE_SCOPE))
    }
}

fn decode_all(segments: &[&str]) -> Result<Vec<String>, Error> {
    segments
        .iter()
        .map(|segment| decode(segment).ok_or_else(|| refused(PROJECT_OUTSIDE_SCOPE)))
        .collect()
}

/// `segment` percent-decoded as a server reads it, or `None` when a `%` is not followed by two
/// hexadecimal digits or the bytes are not UTF-8.
pub(crate) fn decode(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte == b'%' {
            let high = bytes.get(at.saturating_add(1)).and_then(|b| hex(*b))?;
            let low = bytes.get(at.saturating_add(2)).and_then(|b| hex(*b))?;
            out.push(high.wrapping_mul(16) | low);
            at = at.saturating_add(3);
        } else {
            out.push(byte);
            at = at.saturating_add(1);
        }
    }
    String::from_utf8(out).ok()
}

fn hex(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|digit| u8::try_from(digit).ok())
}

#[cfg(test)]
mod tests;
