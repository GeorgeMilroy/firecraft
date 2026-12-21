//! Record families: how a family declares itself to the store (LOC-020, LOC-063, LOC-068), and
//! the families of M1 and M2 (the inventory of spec 004, section 2).

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::{KeyFamily, MaybeSend};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// How the records of a family are found, which decides their store keys (LOC-063).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lookup {
    /// By a natural key, through its keyed hash.
    NaturalKey,
    /// In the order they were added, by a sequence number.
    InOrder,
}

/// What a family declares: its identifier, the schema version this build writes, and how its
/// records are found (LOC-020, LOC-063). The identifiers and versions of the released families
/// are listed in `registries/store-schemas.txt`, and a test compares that file with
/// [`FAMILIES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FamilySpec {
    id: &'static str,
    schema_version: u32,
    lookup: Lookup,
}

impl FamilySpec {
    /// A family called `id`, whose records this build writes at `schema_version`.
    ///
    /// # Panics
    ///
    /// When `id` does not follow LOC-020 or `schema_version` is 0. Declared as a constant, as
    /// every family is, that is an error of the build, not of a running program.
    #[must_use]
    pub const fn new(id: &'static str, schema_version: u32, lookup: Lookup) -> Self {
        assert!(is_family_id(id), "a family identifier follows LOC-020");
        assert!(schema_version >= 1, "schema versions start at 1");
        Self {
            id,
            schema_version,
            lookup,
        }
    }

    /// The identifier.
    #[must_use]
    pub const fn id(self) -> &'static str {
        self.id
    }

    /// The schema version this build writes.
    #[must_use]
    pub const fn schema_version(self) -> u32 {
        self.schema_version
    }

    /// How records are found.
    #[must_use]
    pub const fn lookup(self) -> Lookup {
        self.lookup
    }

    /// The family as the `KeyProtector` port names it.
    #[must_use]
    pub const fn key_family(self) -> KeyFamily {
        KeyFamily::new(self.id)
    }
}

/// Whether `id` is a family identifier as LOC-020 states: lower-case ASCII letters, digits and
/// underscores, starting with a letter.
#[must_use]
pub const fn is_family_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    let [first, ..] = bytes else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    let mut rest = bytes;
    while let [byte, tail @ ..] = rest {
        if !(byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_') {
            return false;
        }
        rest = tail;
    }
    true
}

/// Settings: one record, whose natural key is empty (spec 004, section 2).
pub const SETTINGS: FamilySpec = FamilySpec::new("settings", 1, Lookup::NaturalKey);

/// Connections, found by the connection's ID as its UUID text (spec 004, section 2), at
/// `connections/v2` (LOC-070).
pub const CONNECTIONS: FamilySpec = FamilySpec::new("connections", 2, Lookup::NaturalKey);

/// Credentials, found by the credential's ID as its UUID text (spec 004, section 2), at
/// `credentials/v2` (LOC-070).
pub const CREDENTIALS: FamilySpec = FamilySpec::new("credentials", 2, Lookup::NaturalKey);

/// The workspace session: one record, whose natural key is empty (spec 004, section 2; UX-024).
pub const WORKSPACE_SESSION: FamilySpec =
    FamilySpec::new("workspace_session", 1, Lookup::NaturalKey);

/// Saved queries, found by the saved query's ID (spec 004, section 2; FS-056).
pub const SAVED_QUERIES: FamilySpec = FamilySpec::new("saved_queries", 1, Lookup::NaturalKey);

/// The query history, read in the order the queries were run (spec 004, section 2; FS-055).
pub const QUERY_HISTORY: FamilySpec = FamilySpec::new("query_history", 1, Lookup::InOrder);

/// Known names, found by the connection's ID, the database ID and the path of the name seen
/// (spec 004, section 2; UX-026).
pub const KNOWN_NAMES: FamilySpec = FamilySpec::new("known_names", 1, Lookup::NaturalKey);

/// The activity log, read in the order the entries were begun (spec 004, section 2; JOB-120).
pub const ACTIVITY: FamilySpec = FamilySpec::new("activity", 1, Lookup::InOrder);

/// Undo snapshots, read in the order the before-images were captured (spec 004, section 2;
/// JOB-130).
pub const UNDO_SNAPSHOTS: FamilySpec = FamilySpec::new("undo_snapshots", 1, Lookup::InOrder);

/// The usage history, found by the connection's ID, the service, the resource and the day (spec
/// 004, section 2; PRD-051).
pub const USAGE_HISTORY: FamilySpec = FamilySpec::new("usage_history", 1, Lookup::NaturalKey);

/// Saved views and filters, found by the service, the resource pattern and the name (spec 004,
/// section 2; UX-213).
pub const SAVED_VIEWS: FamilySpec = FamilySpec::new("saved_views", 1, Lookup::NaturalKey);

/// The families M2 adds (spec 004, section 2), in the order of the table there.
pub const M2_FAMILIES: [FamilySpec; 8] = [
    WORKSPACE_SESSION,
    SAVED_QUERIES,
    QUERY_HISTORY,
    KNOWN_NAMES,
    ACTIVITY,
    UNDO_SNAPSHOTS,
    USAGE_HISTORY,
    SAVED_VIEWS,
];

/// Every family this build stores (spec 004, section 2), as the store is opened with them. A
/// family of a later package is added here, with its `FamilySpec`, its record type and its line
/// in `registries/store-schemas.txt`.
pub const FAMILIES: [FamilySpec; 11] = [
    SETTINGS,
    CONNECTIONS,
    CREDENTIALS,
    WORKSPACE_SESSION,
    SAVED_QUERIES,
    QUERY_HISTORY,
    KNOWN_NAMES,
    ACTIVITY,
    UNDO_SNAPSHOTS,
    USAGE_HISTORY,
    SAVED_VIEWS,
];

/// The families M1 stores: the name under which the code and the tests of M1 open the store.
pub const M1_FAMILIES: [FamilySpec; 3] = [SETTINGS, CONNECTIONS, CREDENTIALS];

/// A record family as the store reads and writes it: its declaration and its record type.
///
/// A record's plaintext is the UTF-8 JSON text of the record at its schema version (LOC-068). A
/// record type **must** refuse members it does not know (`#[serde(deny_unknown_fields)]`), and
/// write byte strings as base64url without padding, so that a plaintext that is not valid for its
/// schema version is set aside like a record that fails authentication (LOC-015).
pub trait Family {
    /// The declaration.
    const SPEC: FamilySpec;

    /// The record, at the schema version of [`Family::SPEC`].
    type Record: Serialize + DeserializeOwned + MaybeSend;

    /// The record that `plaintext`, written at `schema_version`, holds, or `None` if it is not a
    /// valid record of that version (LOC-068). A family with older versions reads each of them
    /// here, which is how a migration carries records to the current version (LOC-021); the
    /// default reads the current version only.
    fn decode(schema_version: u32, plaintext: &[u8]) -> Option<Self::Record> {
        if schema_version == Self::SPEC.schema_version() {
            serde_json::from_slice(plaintext).ok()
        } else {
            None
        }
    }

    /// The plaintext of `record` at the current schema version (LOC-068).
    ///
    /// # Errors
    ///
    /// When the record cannot be written as JSON, such as a map with keys that are not text.
    fn encode(record: &Self::Record) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(record).map_err(|_| {
            Error::new(
                Category::Internal,
                error_code!("store.record.not_encodable"),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{FAMILIES, FamilySpec, Lookup, M1_FAMILIES, M2_FAMILIES, is_family_id};
    use firecraft_testkit::covers;

    #[test]
    fn family_identifiers_follow_the_grammar() {
        covers!("LOC-020");
        for good in ["settings", "a", "a1", "saved_queries", "x_9_"] {
            assert!(is_family_id(good), "{good}");
        }
        for bad in [
            "", "_meta", "1a", "Settings", "a-b", "a/b", "a b", "é", "a.b",
        ] {
            assert!(!is_family_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_m1_families_are_found_by_natural_key() {
        covers!("LOC-001", "LOC-063");
        let ids: Vec<&str> = M1_FAMILIES.iter().map(|spec| spec.id()).collect();
        assert_eq!(ids, ["settings", "connections", "credentials"]);
        for spec in M1_FAMILIES {
            assert_eq!(spec.lookup(), Lookup::NaturalKey);
            assert_eq!(spec.key_family().name(), spec.id());
        }
        // The first released migration (LOC-070).
        let versions: Vec<u32> = M1_FAMILIES
            .iter()
            .map(|spec| spec.schema_version())
            .collect();
        assert_eq!(versions, [1, 2, 2]);
        assert_eq!(FamilySpec::new("x", 2, Lookup::InOrder).schema_version(), 2);
    }

    #[test]
    fn the_m2_families_are_named_and_found_as_the_second_table_says() {
        covers!("LOC-001", "LOC-020", "LOC-063");
        let found: Vec<(&str, Lookup)> = M2_FAMILIES
            .iter()
            .map(|spec| (spec.id(), spec.lookup()))
            .collect();
        assert_eq!(
            found,
            [
                ("workspace_session", Lookup::NaturalKey),
                ("saved_queries", Lookup::NaturalKey),
                ("query_history", Lookup::InOrder),
                ("known_names", Lookup::NaturalKey),
                ("activity", Lookup::InOrder),
                ("undo_snapshots", Lookup::InOrder),
                ("usage_history", Lookup::NaturalKey),
                ("saved_views", Lookup::NaturalKey),
            ]
        );
        for spec in M2_FAMILIES {
            assert_eq!(spec.schema_version(), 1, "{}", spec.id());
            assert!(FAMILIES.contains(&spec), "{}", spec.id());
        }
    }

    /// The registry is the record of every released schema version (LOC-020, QA-022): every
    /// version up to the one a family writes must be listed, and every listed family must be
    /// one the build declares, at a version it can read.
    #[test]
    fn the_registry_matches_the_declared_families() {
        covers!("LOC-020", "QA-022");
        let registry = include_str!("../../../registries/store-schemas.txt");
        let listed: Vec<(&str, u32)> = registry
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
            .map(|line| {
                let (family, version) = line.split_once("/v").expect("`<family>/v<version>`");
                (family, version.parse().expect("a version number"))
            })
            .collect();
        for spec in FAMILIES {
            for version in 1..=spec.schema_version() {
                assert!(
                    listed.contains(&(spec.id(), version)),
                    "{}/v{version} is not registered",
                    spec.id()
                );
            }
        }
        for (family, version) in listed {
            let declared = FAMILIES.iter().find(|spec| spec.id() == family);
            assert!(
                declared.is_some_and(|spec| version <= spec.schema_version()),
                "{family}/v{version} is registered but not declared"
            );
        }
    }
}
