//! The scopes a service account asks for, per service (CON-013, SEC-008).
//!
//! The table of CON-013 is [`SCOPE_TABLE`], one row per service or listing, and
//! [`scopes_for`] is the one function that turns an operation's need into the scope set that is
//! requested. A `gcloud` sign-in and a pasted token ask for no scope: their tokens carry the
//! scopes of the user's own sign-in, and a read-only connection is then enforced by the engine
//! alone (SEC-008).

/// What an operation reaches, as the rows of the scope table name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ScopeNeed {
    /// Firebase projects: the listing and `projects.get` (KC-010, KC-293).
    FirebaseProjects,
    /// Cloud Firestore: databases and data (KC-011).
    Firestore,
    /// Authentication: `accounts:batchGet` and `accounts:query` (KC-294).
    Authentication,
    /// Realtime Database: the instance listing (KC-296).
    RealtimeDatabaseInstances,
    /// Realtime Database: data (KC-060, KC-296).
    RealtimeDatabaseData,
    /// Cloud Storage: the buckets linked to Firebase (KC-013).
    StorageBuckets,
    /// Cloud Storage: objects, through the JSON API (KC-295).
    StorageObjects,
}

impl ScopeNeed {
    /// Every row of the table, in its order.
    pub const ALL: [Self; 7] = [
        Self::FirebaseProjects,
        Self::Firestore,
        Self::Authentication,
        Self::RealtimeDatabaseInstances,
        Self::RealtimeDatabaseData,
        Self::StorageBuckets,
        Self::StorageObjects,
    ];
}

/// Whether a connection may change data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Access {
    /// A connection that may write.
    ReadWrite,
    /// A read-only connection (SEC-050).
    ReadOnly,
}

/// The scopes one token is requested with: a set of full scope URLs, in the table's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScopeSet(&'static [&'static str]);

impl ScopeSet {
    /// No scope: the "scope set" of a token that FireCraft does not request itself (a `gcloud`
    /// sign-in or a pasted token), under which such a token is cached (CON-050).
    pub const NONE: Self = Self(&[]);

    /// The scope URLs.
    #[must_use]
    pub const fn scopes(self) -> &'static [&'static str] {
        self.0
    }

    /// Whether the set is empty.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0.is_empty()
    }
}

/// `https://www.googleapis.com/auth/firebase.readonly`.
pub const FIREBASE_READONLY: &str = "https://www.googleapis.com/auth/firebase.readonly";
/// `https://www.googleapis.com/auth/firebase`.
pub const FIREBASE: &str = "https://www.googleapis.com/auth/firebase";
/// `https://www.googleapis.com/auth/datastore`.
pub const DATASTORE: &str = "https://www.googleapis.com/auth/datastore";
/// `https://www.googleapis.com/auth/userinfo.email`.
pub const USERINFO_EMAIL: &str = "https://www.googleapis.com/auth/userinfo.email";
/// `https://www.googleapis.com/auth/firebase.database`.
pub const FIREBASE_DATABASE: &str = "https://www.googleapis.com/auth/firebase.database";
/// `https://www.googleapis.com/auth/devstorage.read_write`.
pub const DEVSTORAGE_READ_WRITE: &str = "https://www.googleapis.com/auth/devstorage.read_write";
/// `https://www.googleapis.com/auth/devstorage.read_only`.
pub const DEVSTORAGE_READ_ONLY: &str = "https://www.googleapis.com/auth/devstorage.read_only";

/// One row of the scope table of CON-013.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeRow {
    /// The service or listing.
    pub need: ScopeNeed,
    /// The scopes requested on a connection that may write.
    pub read_write: ScopeSet,
    /// The scopes requested on a read-only connection.
    pub read_only: ScopeSet,
    /// Whether the scopes requested on a read-only connection let the token read only. Where
    /// they do not, the engine alone enforces read-only (SEC-050), and the connection says so.
    pub read_only_by_scope: bool,
}

/// The scope table of CON-013, as data.
pub const SCOPE_TABLE: [ScopeRow; 7] = [
    ScopeRow {
        need: ScopeNeed::FirebaseProjects,
        read_write: ScopeSet(&[FIREBASE_READONLY]),
        read_only: ScopeSet(&[FIREBASE_READONLY]),
        read_only_by_scope: true,
    },
    ScopeRow {
        need: ScopeNeed::Firestore,
        read_write: ScopeSet(&[DATASTORE]),
        read_only: ScopeSet(&[DATASTORE]),
        read_only_by_scope: false,
    },
    ScopeRow {
        need: ScopeNeed::Authentication,
        read_write: ScopeSet(&[FIREBASE]),
        read_only: ScopeSet(&[FIREBASE]),
        read_only_by_scope: false,
    },
    ScopeRow {
        need: ScopeNeed::RealtimeDatabaseInstances,
        read_write: ScopeSet(&[FIREBASE_READONLY]),
        read_only: ScopeSet(&[FIREBASE_READONLY]),
        read_only_by_scope: true,
    },
    ScopeRow {
        need: ScopeNeed::RealtimeDatabaseData,
        read_write: ScopeSet(&[USERINFO_EMAIL, FIREBASE_DATABASE]),
        read_only: ScopeSet(&[USERINFO_EMAIL, FIREBASE_DATABASE]),
        read_only_by_scope: false,
    },
    ScopeRow {
        need: ScopeNeed::StorageBuckets,
        read_write: ScopeSet(&[FIREBASE]),
        read_only: ScopeSet(&[FIREBASE]),
        read_only_by_scope: false,
    },
    ScopeRow {
        need: ScopeNeed::StorageObjects,
        read_write: ScopeSet(&[DEVSTORAGE_READ_WRITE]),
        read_only: ScopeSet(&[DEVSTORAGE_READ_ONLY]),
        read_only_by_scope: true,
    },
];

/// The row of `need`.
#[must_use]
pub fn scope_row(need: ScopeNeed) -> ScopeRow {
    SCOPE_TABLE
        .iter()
        .find(|row| row.need == need)
        .copied()
        // Every need has a row; a test pins it. This keeps the function total all the same.
        .unwrap_or(ScopeRow {
            need,
            read_write: ScopeSet::NONE,
            read_only: ScopeSet::NONE,
            read_only_by_scope: false,
        })
}

/// The scopes a service account requests for `need` on a connection with `access` (CON-013).
#[must_use]
pub fn scopes_for(need: ScopeNeed, access: Access) -> ScopeSet {
    let row = scope_row(need);
    match access {
        Access::ReadWrite => row.read_write,
        Access::ReadOnly => row.read_only,
    }
}

#[cfg(test)]
mod tests {
    use super::{Access, SCOPE_TABLE, ScopeNeed, ScopeSet, scope_row, scopes_for};
    use firecraft_testkit::covers;

    const AUTH: &str = "https://www.googleapis.com/auth/";

    fn names(set: ScopeSet) -> Vec<&'static str> {
        set.scopes()
            .iter()
            .map(|scope| scope.strip_prefix(AUTH).unwrap())
            .collect()
    }

    /// The table of CON-013, written out as the specification has it: service, scope requested,
    /// scope on a read-only connection.
    #[test]
    fn the_table_is_the_one_in_the_specification() {
        covers!("CON-013", "SEC-008");
        let expected: [(ScopeNeed, &[&str], &[&str], bool); 7] = [
            (
                ScopeNeed::FirebaseProjects,
                &["firebase.readonly"],
                &["firebase.readonly"],
                true,
            ),
            (ScopeNeed::Firestore, &["datastore"], &["datastore"], false),
            (
                ScopeNeed::Authentication,
                &["firebase"],
                &["firebase"],
                false,
            ),
            (
                ScopeNeed::RealtimeDatabaseInstances,
                &["firebase.readonly"],
                &["firebase.readonly"],
                true,
            ),
            (
                ScopeNeed::RealtimeDatabaseData,
                &["userinfo.email", "firebase.database"],
                &["userinfo.email", "firebase.database"],
                false,
            ),
            (
                ScopeNeed::StorageBuckets,
                &["firebase"],
                &["firebase"],
                false,
            ),
            (
                ScopeNeed::StorageObjects,
                &["devstorage.read_write"],
                &["devstorage.read_only"],
                true,
            ),
        ];
        for (need, read_write, read_only, by_scope) in expected {
            assert_eq!(
                names(scopes_for(need, Access::ReadWrite)),
                read_write,
                "{need:?}"
            );
            assert_eq!(
                names(scopes_for(need, Access::ReadOnly)),
                read_only,
                "{need:?}"
            );
            assert_eq!(scope_row(need).read_only_by_scope, by_scope, "{need:?}");
        }
        assert_eq!(SCOPE_TABLE.len(), ScopeNeed::ALL.len());
        for (row, need) in SCOPE_TABLE.iter().zip(ScopeNeed::ALL) {
            assert_eq!(row.need, need);
        }
    }

    #[test]
    fn no_service_is_asked_for_more_than_its_row_and_none_for_cloud_platform() {
        covers!("CON-013", "SEC-008");
        for need in ScopeNeed::ALL {
            for access in [Access::ReadWrite, Access::ReadOnly] {
                let set = scopes_for(need, access);
                assert!(!set.is_empty(), "{need:?}");
                assert!(
                    set.scopes()
                        .iter()
                        .all(|scope| !scope.contains("cloud-platform")),
                    "{need:?}"
                );
            }
        }
        // `accounts:lookup` does not accept `firebase` (KC-294): Authentication asks for nothing
        // else, so the client must use `batchGet` or `query`.
        assert_eq!(
            names(scopes_for(ScopeNeed::Authentication, Access::ReadWrite)),
            ["firebase"]
        );
        assert!(ScopeSet::NONE.is_empty());
    }
}
