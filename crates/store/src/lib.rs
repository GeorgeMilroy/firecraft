//! # firecraft-store (layer L3)
//!
//! Local persistence: the encryption envelope, record schemas and their migrations, on top of the
//! `KvStore`, `KeyProtector` and `Random` ports. It never sees key bytes (ARC-023): it builds
//! every byte of a stored record except the ciphertext, the tag and the keyed hash, which the
//! `KeyProtector` adapter computes.
//!
//! - [`layout`]: the bytes of ADR-0013, as pure functions (LOC-011, LOC-060, LOC-063, LOC-064).
//! - [`family`]: how a record family declares itself, and the families of M1 (LOC-020,
//!   LOC-068).
//! - [`Store`]: opening, reading, writing, counts, migrations and rewrites, the replacement of
//!   the meta key and the epoch (LOC-012, LOC-015, LOC-016, LOC-021 to LOC-023, LOC-061 to
//!   LOC-066, ARC-045).
//! - [`records`]: the records of the `connections` and `credentials` families (spec 004
//!   section 2, LOC-068, LOC-070).
//! - [`workspace`], [`queries`], [`activity`] and [`usage`]: the records of the families of M2
//!   and the operations their users call (spec 004 section 2).
//! - [`retention`]: what retention and the size limit delete (LOC-032, LOC-033).
//! - [`migrations`]: the released migrations of those families, in the order they need
//!   (LOC-021, LOC-070).
//! - [`keeping`]: saving and removing a connection with its credential, and where a credential
//!   is kept on each platform (CON-054, SEC-001, SEC-007, SEC-076).
//! - [`errors`]: the stable codes of its errors.
//!
//! May depend on layers L0 to L2. It must not depend on `engine` or `ui`, on an adapter, on a
//! database library such as `redb` (that belongs in `platform-native`), or on an interface
//! library. Store schema versions are allocated in `registries/store-schemas.txt` (QA-022).

pub mod activity;
pub mod errors;
pub mod family;
pub mod keeping;
pub mod layout;
pub mod migrations;
pub mod queries;
pub mod records;
pub mod retention;
mod store;
pub mod usage;
pub mod workspace;

#[cfg(test)]
mod tests;

pub use family::{
    ACTIVITY, CONNECTIONS, CREDENTIALS, FAMILIES, Family, FamilySpec, KNOWN_NAMES, Lookup,
    M1_FAMILIES, M2_FAMILIES, QUERY_HISTORY, SAVED_QUERIES, SAVED_VIEWS, SETTINGS, UNDO_SNAPSHOTS,
    USAGE_HISTORY, WORKSPACE_SESSION,
};
pub use layout::Pointer;
pub use store::{
    Change, Complete, Deletion, FamilyStatus, Fencing, Found, Listed, Listing, Ports, RecordKey,
    Refusal, SavedCredentials, Stopped, Store, StoredSize, UnreadableRecord, Witness,
};
