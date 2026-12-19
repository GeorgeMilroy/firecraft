# ADR-0006 · redb on desktop, IndexedDB on the web, one storage port

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-19 |

## Context

FireCraft needs a small local database for settings, connections, saved queries, job checkpoints
and an activity log with undo snapshots that can grow to hundreds of megabytes. It must be
crash-safe, work in pure Rust on desktop, and have an equivalent in the browser. Every value is
encrypted before it is stored (ADR-0005), so the database sees opaque bytes and cannot index or
query their contents.

## Decision

Define one **`KvStore` port**: ordered keys, opaque values, atomic write batches, range scans.
Implement it with **redb** on desktop and **IndexedDB** on the web. The `store` crate above it owns
record schemas, the record envelope (sealed and opened through the `KeyProtector` port), indexes
built from keyed hashes, migrations and retention, and is identical on both platforms.

## Consequences

- redb is pure Rust, transactional and crash-safe, which keeps the build free of C code and matches
  ARC-001's spirit.
- Because values are ciphertext, a relational engine's query features would be unused; a key-value
  store is the honest fit.
- Queries FireCraft needs locally (newest activity first, saved queries for a collection) are
  served by ordered keys and small secondary indexes maintained by the `store` crate.
- IndexedDB is asynchronous and transaction-scoped; the port is asynchronous to suit it.
- IndexedDB ends a transaction as soon as it is idle, so a transaction cannot wait for an
  encryption call (KC-089). The port therefore offers batches of writes prepared beforehand, not
  transactions that read and then write (ARC-024). Sequences that need both are serialized by the
  engine under the instance lock, and a migration writes a new generation of a family and then
  switches one pointer record (LOC-021).
- The store is not human-readable. Settings export (LOC-040) is the readable form.
- Two backends must be kept equivalent. A shared conformance test suite runs against both, and
  against the in-memory fake.

## Alternatives considered

- **SQLite.** Mature and queryable. Rejected: it adds C code to a pure-Rust build, needs a
  different mechanism in the browser anyway, and its query power is wasted on encrypted values.
- **Plain files (JSON or TOML) with atomic renames.** Fine for settings. Rejected for the activity
  log and snapshots, which need many small atomic writes and range reads.
- **The browser's origin-private file system with the same engine as desktop.** Attractive for
  parity. Rejected for now: synchronous access is limited to worker threads, which the web build
  does not use.
