//! # firecraft-store (layer L3)
//!
//! Local persistence: the encryption envelope, record schemas and their migrations, on top of the
//! `KvStore` and `KeyProtector` ports. It never sees key bytes (ARC-023).
//!
//! May depend on layers L0 to L2. It must not depend on `engine` or `ui`, on an adapter, on a
//! database library such as `redb` (that belongs in `platform-native`), or on an interface
//! library. Store schema versions are allocated in `registries/store-schemas.txt` (QA-022).
