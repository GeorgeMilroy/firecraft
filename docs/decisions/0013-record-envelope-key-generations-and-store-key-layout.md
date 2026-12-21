# ADR-0013 · Record envelope, key generations and store key layout

| | |
| --- | --- |
| Status | Accepted |
| Date | 2026-12-20 |
| Accepted | 2026-12-22, by the project owner |

## Context

[ADR-0005](0005-credential-and-data-protection.md) decides that every saved value is sealed with
AES-256-GCM under a key of its record family, with random 96-bit nonces, associated data that binds
a record to its place, and family keys derived on desktop from the device-bound key with HKDF-SHA-256.
It requires a family key to be replaced before it has sealed 2^32 records.
[ADR-0006](0006-local-store.md) decides on one `KvStore` port with ordered keys and atomic write
batches, and that a migration writes a new generation of a family and then switches one pointer
record. Neither record fixes the bytes: how a sealed record is laid out, how the associated data is
built, how keys are derived, which key a generation uses, how the seals under one key are counted,
how store keys are formed, or how a reader learns the schema version of what it reads. Two
implementations of the same rows could differ in each, and a stored record could not be read by the
other. This record fixes them, so that a reader can compute by hand the store key and the bytes of a
record from the device-bound key, the family, the natural key, the generation and the schema version.

It refines ADR-0006 without changing it. It extends two decisions of ADR-0005, which is not edited:

- the label from which a family key is derived on desktop (ADR-0005's second decision,
  `firecraft/v1/family/<family>`) gains the generation at its end, so that each generation of a
  family has a key of its own;
- the number of seals after which a key is replaced (ADR-0005's fifth decision, 2^32) becomes 2^31.

Where the two records differ, this one holds once it is accepted. The rows that state the layout are
LOC-011, LOC-012, LOC-013, LOC-019, LOC-021, LOC-023, LOC-060, LOC-061 and LOC-063 to LOC-066 of
[spec 004](../specs/004-local-data.md); a row states the rule, this record gives the reasons.

## Decision

1. **The envelope.** A stored record is `0x01 ‖ nonce ‖ ciphertext ‖ tag`: the envelope version 1
   (one byte), a 96-bit (12-byte) nonce from the `Random` port, the AES-256-GCM ciphertext, which is
   as long as the plaintext, and the 128-bit (16-byte) tag. A record is therefore 29 bytes longer
   than its plaintext. A later envelope takes a new first byte, so a reader always knows which
   layout it holds before it reads anything else.
2. **The associated data** is four parts in this order, each preceded by its length in bytes as a
   32-bit unsigned big-endian integer: the envelope version (one byte, `0x01`), the family
   identifier (UTF-8), the store key (UTF-8) and the schema version (itself a 32-bit unsigned
   big-endian integer). The first length is therefore always 1 and the last always 4. Each part is
   length-framed so that no two different inputs give the same bytes: without the lengths, a family
   `ab` with key `c…` and a family `a` with key `bc…` would authenticate each other's records. A
   record moved to another key, another family or another schema version fails authentication. The
   envelope version is in it so that a later envelope which reuses a key can never read a version-1
   record as its own. The schema version is the one that the pointer record names for the record's
   generation (decision 5).
3. **Key derivation.** On desktop every key is derived with HKDF-SHA-256 (RFC 5869) with no salt,
   which RFC 5869 defines as HashLen (32) zero bytes, the 32-byte device-bound key as input keying
   material, and 32 bytes of output. The `info` values are the ASCII bytes of
   `firecraft/v1/family/<family id>/g<generation>` for the AES-256-GCM key of one generation of a
   family, `firecraft/v1/index` for the HMAC-SHA-256 index key and `firecraft/v1/meta/g<m>` for the
   AES-256-GCM key of meta generation *m*. Every generation is written in decimal without leading
   zeros and starts at 1. The generation is part of the label so that a key can be replaced by
   moving to the next generation, without touching the device-bound key and without disturbing any
   other family. Family identifiers cannot contain `/` (LOC-020), so no two labels collide. On the
   web, each of these keys is generated inside WebCrypto, as ADR-0005 says for family keys, the key
   of a generation when that generation is first written; everything else in this layout is the
   same on both.
4. **Store keys** are UTF-8 (in practice ASCII), and every record, the store's own included, is kept
   in one table of the `KvStore` port, named `records`.
   - A record that is found by its natural key has the key
     `<family id>/g<generation>/<64 lower-case hexadecimal digits>`. The digits are HMAC-SHA-256
     under the index key of the family identifier's length as a 32-bit unsigned big-endian integer,
     the family identifier, and the bytes of the record's natural key, in that order. The family
     identifier is in the input so that the same natural key in two families gives unrelated store
     keys, and nothing shows that two families hold the same project or path. The generation is not
     in the input; a record keeps its suffix across generations.
   - A record of a family read in order has the key
     `<family id>/g<generation>/<16 lower-case hexadecimal digits>`: a 64-bit sequence number of
     that family and generation, written most significant digit first so that byte order is
     numeric order. It starts at 1, and each new record takes one more than the highest present. It
     is never a time, which would reveal when a record was written.
   - The generation in a store key is written in decimal without leading zeros, as in the label.
     Generations start at 1. Each family's natural key (which bytes, in which encoding), or that it
     is read in order, is named in the family inventory of spec 004.
5. **The store's own records** are sealed under the key of the live meta generation *m*, with the
   family identifier `_meta` in the associated data, which the grammar of LOC-020 cannot produce,
   their own store key, and schema version 1. Their layout changes only with the store format
   version. Every one of them lives under the prefix `_meta/g<m>/`, so that the meta generation is
   read from the store keys themselves and needs no pointer. They are:
   - `_meta/g<m>/format`: the store format version, a 32-bit unsigned big-endian integer; this
     record describes version 1.
   - `_meta/g<m>/count`: the reserved seal count of meta generation *m* (64-bit unsigned
     big-endian).
   - `_meta/g<m>/epoch`, on the web only: the epoch of the tab that holds the store (64-bit unsigned
     big-endian), which fences a tab that lost the store (ARC-045).
   - `_meta/g<m>/current/<family id>`: the family's live generation (32-bit), that generation's
     schema version (32-bit) and its reserved seal count (64-bit), all unsigned big-endian, in this
     order: 16 bytes. This is where a reader learns the schema version it must put into the
     associated data.
   - `_meta/g<m>/next/<family id>`: the same three values for a generation that is being written by
     a migration or a rewrite. Its count is reserved before the first seal under that generation's
     key.

   At open the store lists the keys that begin with `_meta/g`; they must all carry one generation
   number, which is the live meta generation. The first batch of a new store writes
   `_meta/g1/format` with 1 and `_meta/g1/count` with 4,096, which covers that batch's own
   seals. A family's first records are written under generation 1; its first `current` record names
   generation 1, the family's registered schema version and a count of 4,096, or the multiple of
   4,096 that its first batch needs, and is committed before, or in the same batch as, the first
   record sealed under that generation's key.
6. **Counts.** The seals under every key are counted: a family generation's in the record that
   names it (`current` for the live generation, `next` for one being written), a meta generation's
   in its `count`. A count is reserved in steps of 4,096: for seals that the count does not yet
   cover, the store raises it by as many steps as they need, and commits the raised count no later
   than the batch that stores the first of them. The seal of a `count` record is covered by the
   value it carries, and the seal of a `current` or `next` record by the meta generation's count
   raised in the same batch. A seal whose batch did not commit is never stored; the process that
   made it counts it for as long as it holds the store, and an opening that starts again after
   another instance's change counts the seals of its earlier attempts. The few seals of a failed
   batch that a later process makes again under the same derived key, such as a meta key
   replacement started anew, are covered by the margin of the bound (decision 7). A crash can
   therefore leave the count too high, never too low. Because the seals that a
   process reserved but did not make cannot be known after it ends, every reserved seal counts as
   made when the store is opened, and a count is never lowered. A start of the app or the CLI that
   writes therefore uses at most 4,096 of a count, so one generation lasts at least 2^31 / 4,096 =
   2^19 (524,288) such starts, and the cost is one durable write of a count per 4,096 seals. A
   larger step would save writes that cost little and use a key up after fewer starts. The count
   raised for a takeover (ARC-045) covers the instance's own records of that start, so a start
   that takes the store over and writes still uses one step.
7. **The bound.** Before a generation's count reaches 2^31, its key is replaced. By ADR-0005's
   analysis, the chance that two of *n* records sealed under one key share a random nonce is about
   n² / 2^97; at 2^31 records that is about 2^-35. The bound is half of ADR-0005's 2^32 and is a
   conservative choice: it leaves 2^31 seals of margin, so that a replacement that cannot start at
   once (a crash, a full disk, the app closed while it runs) does not carry a key past the bound
   ADR-0005 sets.
   - A family is rewritten into a new generation under that generation's key (decision 8).
   - The meta key is replaced the same way, in one batch: the store writes every one of its own
     records again under meta generation *m*+1, with a `count` of one step, which covers these
     seals, and deletes every key under `_meta/g<m>/`. An interrupted replacement therefore leaves
     generation *m* intact and nothing of *m*+1, and an atomic batch can never leave two meta
     generations. The instance that holds the store replaces the meta key while a takeover,
     two seals, still fits below 2^31. An instance that finds no room for a takeover takes the
     store over by the replacement itself: the batch writes the next epoch under the new meta
     key and requires the old count record to be unchanged. On desktop, where the new key is
     derived, the seals of a replacement batch that fails are not covered by a stored count; a
     later attempt seals the same few records again under the same key, which the margin of this
     bound absorbs.
8. **Migrations and rewrites** both use a new generation, numbered one more than the live one. The
   store writes `next` for it, then every record of the family again under the new generation's key,
   with the new schema version for a migration and the same one for a rewrite, beside the old
   generation. One batch then writes `current` with the new generation, its schema version and the
   count from `next`, and deletes `next`. Once that batch is committed the old generation's records
   are deleted, and at start every record of a generation that neither `current` nor `next` names is
   deleted, in a family whose pointer records the build could open and does not refuse. An
   interrupted migration or rewrite leaves the old generation live and intact (ARC-024), and is
   started again under the same generation number: the records already written under it are
   deleted, and its count continues from the value reserved in `next`.
9. **What a build refuses.** The whole store, untouched and with the reason, when its `format`
   record names a version higher than the build knows, when the store holds records but no key that
   begins with `_meta/g` or no readable `format` record, or when it holds keys of two meta
   generations. One family, untouched and with the reason, when its `current` or `next` names a
   schema version higher than the build knows, or one of its records has an envelope version the
   build does not know. A build follows `current` to any generation number: a generation is a
   counter, not a version, and a rewrite by a newer build changes nothing that an older build needs
   to know.
10. **A byte-exact vector.** The conformance suite of ADR-0006 holds a fixed test vector: a
    device-bound key, a family, a generation, a natural key, a schema version, a plaintext and a
    nonce for each sealed record, with the keys derived from them (the family key, the index key and
    the key of meta generation 1), and the store key, the associated data and the record bytes they
    give, for one record and for its family's `current` record under meta generation 1. The
    desktop and the web adapters both reproduce it; the web adapter, which derives nothing, starts
    from the vector's derived keys.
11. **What a record holds, and where the web keeps its keys.** A family record's plaintext is the
    UTF-8 JSON text of the record at its schema version, with byte strings as base64url without
    padding (LOC-068). On the web the keys are WebCrypto keys in an object store `keys` of the same
    database, named `family/<family id>/g<generation>`, `index` and `meta/g<m>`; a generation's
    key is stored before the first batch that holds a record sealed under it and deleted only
    after that generation's records are gone (LOC-067). Ordering the two stores this way needs no
    transaction across them: a crash between the steps leaves a key without records, which the
    next start removes, never records without their key.

## Consequences

- One layout serves desktop and web, and the vector of decision 10 checks the bytes of a record on
  both.
- **Authentication binds a record to its place, and no more.** It does not detect a record replaced
  by an older version of itself, a deleted record or an older pointer record. Someone who can write
  the store's files and kept an older copy of them can put back an earlier version of a record or
  delete records without the app noticing. Detecting that would need a value kept outside the store,
  which is out of proportion to what the store protects.
- **What stays visible without a key:** which families hold records, how many records each holds,
  the size of each record, and the order of the records of a family read in order.
- Replacing a key is an ordinary rewrite: no change to the device-bound key, the keychain item or any
  other family.
- The count costs one extra durable write per 4,096 seals under a key, and one per start of the app
  or the CLI that seals under that key, because a start cannot use what an earlier process reserved.
  A generation written at every start is replaced after at least 2^19 such starts, which is cheap:
  the families of M1 are small, and the store's own records are a handful.
- A family that is rewritten needs room for two generations for as long as the rewrite lasts.
- Changing any part of this layout is a change of the envelope version or of the store format
  version, and needs a migration (LOC-021).

## Alternatives considered

- **No envelope version byte.** Smaller by one byte. Rejected: a later layout could not be told from
  this one without trying to decrypt it.
- **The envelope version outside the associated data.** Rejected: a later envelope that reused a key
  could then accept a version-1 record as its own.
- **Associated data joined with a separator.** Rejected: a separator can occur inside a store key, so
  two different inputs could give the same bytes.
- **A keyed hash of the natural key alone.** Rejected: the same project ID would give the same store
  key suffix in every family and link records across families.
- **A time as the ordered suffix.** Rejected: it reveals when each record was written.
- **The schema version in the envelope.** Rejected: the pointer record already has to name the live
  generation, and naming its schema version there keeps every record of a generation consistent.
- **The key version kept in the record, not in the label.** Rejected: the key would still have to be
  found from somewhere, and the label is where derivation already takes its input.
- **A new device-bound key to replace a family key.** Rejected: it would replace every family's key
  and the keychain item at once.
- **A count raised with every seal.** Exact. Rejected: it needs a stored value updated in step with
  every write, which ADR-0005 rules out for the browser's store.
- **Counter nonces instead of random ones.** Rejected by ADR-0005 for the same reason.
- **A meta key without generations.** Rejected: because every writing start uses a step of its
  count, it wears out with the number of starts, not with the amount of data, and could not be
  replaced without erasing the store.
- **A pointer record naming the live meta generation.** Rejected: that record would itself need a
  key; with the generation in every store key of the store's own records, one batch replaces them
  all.
- **Replace at ADR-0005's 2^32.** Rejected: it leaves no margin for a rewrite that cannot start at
  once.
- **Refusing a family whose generation a build does not know.** Rejected: a rewrite creates a new
  generation under the same schema, and an older build must still read it.
