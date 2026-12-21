//! Database names and the paths of collections and documents (KC-517, FS-007, FS-093).

use std::fmt;

use crate::literal::StaticText;

use super::id::{IdRule, check_id};
use super::limits::{MAX_COLLECTION_DEPTH, MAX_DOCUMENT_NAME_BYTES};

/// The full name of a database, `projects/{project}/databases/{database}`.
///
/// Its parts are only checked to be non-empty and free of `/`, so that the name can be taken
/// apart again; [`check_database_id`](super::check_database_id) checks a database ID a user
/// typed. Its `Debug` form shows neither part.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DatabaseName {
    project: String,
    database: String,
}

impl fmt::Debug for DatabaseName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DatabaseName")
    }
}

fn is_segment(text: &str) -> bool {
    !text.is_empty() && !text.contains('/')
}

impl DatabaseName {
    /// The database `database` of `project`; `None` when either is empty or holds a `/`.
    #[must_use]
    pub fn new(project: &str, database: &str) -> Option<Self> {
        (is_segment(project) && is_segment(database)).then(|| Self {
            project: project.to_owned(),
            database: database.to_owned(),
        })
    }

    /// The project ID.
    #[must_use]
    pub fn project(&self) -> &str {
        &self.project
    }

    /// The database ID.
    #[must_use]
    pub fn database(&self) -> &str {
        &self.database
    }

    /// `projects/{project}/databases/{database}`.
    #[must_use]
    pub fn format(&self) -> String {
        format!("projects/{}/databases/{}", self.project, self.database)
    }

    /// Reads `projects/{project}/databases/{database}`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let rest = text.strip_prefix("projects/")?;
        let (project, database) = rest.split_once("/databases/")?;
        Self::new(project, database)
    }

    /// The resource name of `path` in this database,
    /// `projects/{p}/databases/{d}/documents/{path}`.
    #[must_use]
    pub fn resource_name(&self, path: &AnyPath) -> String {
        format!("{}/documents/{}", self.format(), path.format())
    }

    /// The UTF-8 bytes of [`DatabaseName::resource_name`], the measure of the 6 KiB limit on a
    /// document name until KC-615 settles how Google measures it (FS-093, FS-007): the largest of
    /// the readings, so that FireCraft refuses every name the server would refuse.
    #[must_use]
    pub fn resource_name_len(&self, path: &AnyPath) -> usize {
        self.resource_name(path).len()
    }

    /// Splits a document's resource name, as the REST API writes it (`name`, `referenceValue`),
    /// into its database and its path. The path is only checked for its structure (see
    /// [`DocumentPath::from_segments`]).
    #[must_use]
    pub fn split_document_name(text: &str) -> Option<(Self, DocumentPath)> {
        let rest = text.strip_prefix("projects/")?;
        let (project, rest) = rest.split_once("/databases/")?;
        let (database, path) = rest.split_once("/documents/")?;
        Some((
            Self::new(project, database)?,
            DocumentPath::from_text(path)?,
        ))
    }
}

/// The rule a path breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PathRule {
    /// A segment breaks a rule of KC-517 (an empty text is an empty first segment).
    Id(IdRule),
    /// An odd number of segments where a document path was expected.
    NotDocument,
    /// An even number of segments where a collection path was expected.
    NotCollection,
    /// The resource name is longer than 6 KiB (FS-007, FS-093).
    NameTooLong,
    /// More than 100 nested collections (KC-517).
    TooDeep,
}

impl PathRule {
    /// The rule's stable name, for a fact.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::Id(rule) => rule.name(),
            Self::NotDocument => crate::text!("path_not_document"),
            Self::NotCollection => crate::text!("path_not_collection"),
            Self::NameTooLong => crate::text!("document_name_too_long"),
            Self::TooDeep => crate::text!("collections_too_deep"),
        }
    }
}

/// Why a path was refused: the rule, and the segment, counted from 1, that breaks it (0 when the
/// rule is about the whole path). Neither is any of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PathError {
    /// The rule broken.
    pub rule: PathRule,
    /// The segment, from 1, or 0 for the whole path.
    pub segment: usize,
}

/// Splits `text` at `/` and checks each segment against KC-517.
fn checked_segments(text: &str) -> Result<Vec<String>, PathError> {
    text.split('/')
        .enumerate()
        .map(|(index, segment)| {
            check_id(segment)
                .map(|()| segment.to_owned())
                .map_err(|rule| PathError {
                    rule: PathRule::Id(rule),
                    segment: index.saturating_add(1),
                })
        })
        .collect()
}

/// Splits `text` at `/`, `None` when a segment is empty.
fn structural_segments(text: &str) -> Option<Vec<String>> {
    text.split('/')
        .map(|segment| (!segment.is_empty()).then(|| segment.to_owned()))
        .collect()
}

/// The number of collections in a path of `segments` segments: one per odd segment.
const fn collections_in(segments: usize) -> usize {
    segments.saturating_add(1) / 2
}

/// The path of a collection: an odd number of segments, a collection ID first and last.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CollectionPath {
    segments: Vec<String>,
}

/// The path of a document: an even number of segments, a document ID last.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocumentPath {
    segments: Vec<String>,
}

impl fmt::Debug for CollectionPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CollectionPath(<{} segments>)", self.segments.len())
    }
}

impl fmt::Debug for DocumentPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DocumentPath(<{} segments>)", self.segments.len())
    }
}

/// A collection path or a document path, by the parity of its segments.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AnyPath {
    /// An odd number of segments.
    Collection(CollectionPath),
    /// An even number of segments.
    Document(DocumentPath),
}

impl AnyPath {
    /// Reads a path typed by the user: segments separated by `/`, each valid under KC-517, a
    /// collection when odd in number and a document when even (FS-007). The limits of the
    /// whole name are [`AnyPath::check_limits`].
    ///
    /// # Errors
    ///
    /// [`PathError`] naming the first segment that breaks a rule.
    pub fn parse(text: &str) -> Result<Self, PathError> {
        let segments = checked_segments(text)?;
        Ok(Self::of_segments(segments))
    }

    fn of_segments(segments: Vec<String>) -> Self {
        if segments.len().is_multiple_of(2) {
            Self::Document(DocumentPath { segments })
        } else {
            Self::Collection(CollectionPath { segments })
        }
    }

    /// The segments.
    #[must_use]
    pub fn segments(&self) -> &[String] {
        match self {
            Self::Collection(path) => &path.segments,
            Self::Document(path) => &path.segments,
        }
    }

    /// The segments joined by `/`.
    #[must_use]
    pub fn format(&self) -> String {
        self.segments().join("/")
    }

    /// The number of collections the path passes through, which KC-517 limits to 100.
    #[must_use]
    pub fn collection_depth(&self) -> usize {
        collections_in(self.segments().len())
    }

    /// Checks the limits of the whole name in `database`: its resource name at most 6 KiB of
    /// UTF-8 (FS-007, FS-093, the largest reading until KC-615 is settled) and at most 100
    /// nested collections (KC-517).
    ///
    /// # Errors
    ///
    /// [`PathError`] with segment 0 and [`PathRule::NameTooLong`] or [`PathRule::TooDeep`].
    pub fn check_limits(&self, database: &DatabaseName) -> Result<(), PathError> {
        if self.collection_depth() > MAX_COLLECTION_DEPTH {
            return Err(PathError {
                rule: PathRule::TooDeep,
                segment: 0,
            });
        }
        if database.resource_name_len(self) > MAX_DOCUMENT_NAME_BYTES {
            return Err(PathError {
                rule: PathRule::NameTooLong,
                segment: 0,
            });
        }
        Ok(())
    }
}

impl CollectionPath {
    /// The root collection `id`; `None` when it is empty or holds a `/`.
    #[must_use]
    pub fn root(id: &str) -> Option<Self> {
        is_segment(id).then(|| Self {
            segments: vec![id.to_owned()],
        })
    }

    /// Reads a collection path typed by the user (see [`AnyPath::parse`]).
    ///
    /// # Errors
    ///
    /// [`PathError`]; [`PathRule::NotCollection`] for a document path.
    pub fn parse(text: &str) -> Result<Self, PathError> {
        match AnyPath::parse(text)? {
            AnyPath::Collection(path) => Ok(path),
            AnyPath::Document(path) => Err(PathError {
                rule: PathRule::NotCollection,
                segment: path.segments.len(),
            }),
        }
    }

    /// A path whose segments are only checked for its structure: odd in number, none empty or
    /// holding `/`. For a path the server named, which FireCraft opens whatever its IDs (FS-007).
    #[must_use]
    pub fn from_segments(segments: Vec<String>) -> Option<Self> {
        (!segments.len().is_multiple_of(2) && segments.iter().all(|segment| is_segment(segment)))
            .then_some(Self { segments })
    }

    /// [`CollectionPath::from_segments`] of `text` split at `/`.
    #[must_use]
    pub fn from_text(text: &str) -> Option<Self> {
        Self::from_segments(structural_segments(text)?)
    }

    /// The segments.
    #[must_use]
    pub fn segments(&self) -> &[String] {
        &self.segments
    }

    /// The collection ID.
    #[must_use]
    pub fn id(&self) -> &str {
        self.segments.last().map_or("", String::as_str)
    }

    /// The segments joined by `/`.
    #[must_use]
    pub fn format(&self) -> String {
        self.segments.join("/")
    }

    /// The document this collection is under; `None` for a root collection.
    #[must_use]
    pub fn parent(&self) -> Option<DocumentPath> {
        let count = self.segments.len().checked_sub(1)?;
        (count >= 2).then(|| DocumentPath {
            segments: self.segments.iter().take(count).cloned().collect(),
        })
    }

    /// The document `id` in this collection; `None` when `id` is empty or holds a `/`.
    #[must_use]
    pub fn document(&self, id: &str) -> Option<DocumentPath> {
        is_segment(id).then(|| {
            let mut segments = self.segments.clone();
            segments.push(id.to_owned());
            DocumentPath { segments }
        })
    }

    /// The number of collections the path passes through, itself included.
    #[must_use]
    pub fn collection_depth(&self) -> usize {
        collections_in(self.segments.len())
    }
}

impl DocumentPath {
    /// Reads a document path typed by the user (see [`AnyPath::parse`]).
    ///
    /// # Errors
    ///
    /// [`PathError`]; [`PathRule::NotDocument`] for a collection path.
    pub fn parse(text: &str) -> Result<Self, PathError> {
        match AnyPath::parse(text)? {
            AnyPath::Document(path) => Ok(path),
            AnyPath::Collection(path) => Err(PathError {
                rule: PathRule::NotDocument,
                segment: path.segments.len(),
            }),
        }
    }

    /// A path whose segments are only checked for its structure: even in number and at least
    /// two, none empty or holding `/`. For a path the server named, which FireCraft opens
    /// whatever its IDs (FS-007); a write checks the IDs ([`validate_write`](super::validate_write)).
    #[must_use]
    pub fn from_segments(segments: Vec<String>) -> Option<Self> {
        (!segments.is_empty()
            && segments.len().is_multiple_of(2)
            && segments.iter().all(|segment| is_segment(segment)))
        .then_some(Self { segments })
    }

    /// [`DocumentPath::from_segments`] of `text` split at `/`.
    #[must_use]
    pub fn from_text(text: &str) -> Option<Self> {
        Self::from_segments(structural_segments(text)?)
    }

    /// The segments.
    #[must_use]
    pub fn segments(&self) -> &[String] {
        &self.segments
    }

    /// The document ID.
    #[must_use]
    pub fn id(&self) -> &str {
        self.segments.last().map_or("", String::as_str)
    }

    /// The segments joined by `/`.
    #[must_use]
    pub fn format(&self) -> String {
        self.segments.join("/")
    }

    /// The collection the document is in.
    #[must_use]
    pub fn parent(&self) -> CollectionPath {
        let count = self.segments.len().saturating_sub(1);
        CollectionPath {
            segments: self.segments.iter().take(count).cloned().collect(),
        }
    }

    /// The subcollection `id` of this document; `None` when `id` is empty or holds a `/`.
    #[must_use]
    pub fn collection(&self, id: &str) -> Option<CollectionPath> {
        is_segment(id).then(|| {
            let mut segments = self.segments.clone();
            segments.push(id.to_owned());
            CollectionPath { segments }
        })
    }

    /// The number of collections the path passes through.
    #[must_use]
    pub fn collection_depth(&self) -> usize {
        collections_in(self.segments.len())
    }

    /// The path as an [`AnyPath`].
    #[must_use]
    pub fn to_any(&self) -> AnyPath {
        AnyPath::Document(self.clone())
    }
}
