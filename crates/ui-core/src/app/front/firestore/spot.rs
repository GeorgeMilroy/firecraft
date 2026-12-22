//! Where in a Firestore database something is, and the tab types that show it (FS-300).

use firecraft_i18n::tr;

use crate::app::workspace::model::{KindId, Place};
use crate::wire;

/// The root collections of a database.
pub const DATABASE: KindId = KindId::fixed(wire!("firestore.database"));
/// The documents of a collection.
pub const COLLECTION: KindId = KindId::fixed(wire!("firestore.collection"));
/// One document.
pub const DOCUMENT: KindId = KindId::fixed(wire!("firestore.document"));

/// What the ending of a [`Spot`] names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpotKind {
    Database,
    Collection,
    Document,
}

impl SpotKind {
    /// The kind in words, for assistive technology and headings.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Database => tr!("Database"),
            Self::Collection => tr!("Collection"),
            Self::Document => tr!("Document"),
        }
    }
}

/// A database, a collection or a document of a connection.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Spot {
    /// The connection's ID.
    pub connection: String,
    /// The database's ID.
    pub database: String,
    /// The path in the database; none for the database itself.
    path: Option<String>,
}

/// The kind only: the IDs are the project's data (SEC-091).
impl std::fmt::Debug for Spot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(wire!("spot")).field(&self.kind()).finish()
    }
}

impl Spot {
    #[must_use]
    pub fn database(connection: impl Into<String>, database: impl Into<String>) -> Self {
        Self {
            connection: connection.into(),
            database: database.into(),
            path: None,
        }
    }

    /// The place `path` in the same database.
    #[must_use]
    pub fn at(&self, path: impl Into<String>) -> Self {
        Self {
            path: Some(path.into()).filter(|path| !path.is_empty()),
            ..self.clone()
        }
    }

    /// The place `id` directly below this one.
    #[must_use]
    pub fn below(&self, id: &str) -> Self {
        match &self.path {
            Some(path) => self.at(format!("{path}/{id}")),
            None => self.at(id),
        }
    }

    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    #[must_use]
    pub fn kind(&self) -> SpotKind {
        match &self.path {
            None => SpotKind::Database,
            Some(path) if path.split('/').count() & 1 == 1 => SpotKind::Collection,
            Some(_) => SpotKind::Document,
        }
    }

    /// Its own ID: the last segment of the path, or the database's ID.
    #[must_use]
    pub fn id(&self) -> &str {
        self.path.as_deref().map_or(&self.database, |path| {
            path.rsplit('/').next().unwrap_or(path)
        })
    }

    /// The places from the database to this one, this one last.
    #[must_use]
    pub fn trail(&self) -> Vec<Self> {
        let root = Self::database(&self.connection, &self.database);
        let mut trail = vec![root];
        for id in self.path.iter().flat_map(|path| path.split('/')) {
            if let Some(next) = trail.last().map(|last| last.below(id)) {
                trail.push(next);
            }
        }
        trail
    }

    /// The tab that shows it.
    #[must_use]
    pub fn place(&self) -> Place {
        Place {
            kind: match self.kind() {
                SpotKind::Database => DATABASE,
                SpotKind::Collection => COLLECTION,
                SpotKind::Document => DOCUMENT,
            },
            connection: self.connection.clone(),
            database: Some(self.database.clone()),
            service: Some(wire!("firestore").to_owned()),
            path: self.path.clone(),
        }
    }

    /// What the tab at `place` shows; none for a tab of another type.
    #[must_use]
    pub fn of(place: &Place) -> Option<Self> {
        let ours = [DATABASE, COLLECTION, DOCUMENT].contains(&place.kind);
        let spot = Self {
            connection: place.connection.clone(),
            database: place.database.clone()?,
            path: place.path.clone(),
        };
        (ours && spot.place().kind == place.kind).then_some(spot)
    }
}
