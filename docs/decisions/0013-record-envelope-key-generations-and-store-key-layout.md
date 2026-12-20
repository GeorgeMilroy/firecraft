# ADR-0013 · Record envelope, key generations and store key layout

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-20 |

## Context

[ADR-0005](0005-credential-and-data-protection.md) decides that every saved value is sealed with
AES-256-GCM under a key of its record family, with random 96-bit nonces, associated data that binds
a record to its place, and family keys derived on desktop from the device-bound key with HKDF-SHA-256.
It requires a family key to be replaced before it has sealed 2^32 records.
[ADR-0006](0006-local-store.md) decides on one `KvStore` port with ordered keys and atomic write
batches, and that a migration writes a new generation of a family and then switches one pointer
record. Neither record fixes the bytes: how a sealed record is laid out, how the associated data is
built, which key a generation uses, how the seals under one key are counted, or how store keys are
formed. Two implementations of the same rows could differ in each, and a stored record could not be
read by the other. This record fixes them, as a refinement of ADR-0005 and ADR-0006 that changes
neither decision. The rows that state the layout are LOC-011, LOC-012, LOC-019 and LOC-021 of
[spec 004](../specs/004-local-data.md).

## Decision

1. **The envelope.** A stored record is `0x01 ‖ nonce ‖ ciphertext ‖ tag`. The first byte is the
   envelope version; version 1 is the 96-bit random nonce and the AES-256-GCM output of ADR-0005.
   A later envelope takes a new first byte, so a reader always knows which layout it holds before it
   reads anything else.
2. **The associated data** is the family identifier, the store key and the schema version, in that
   order, each preceded by its length as a 32-bit unsigned big-endian integer; the schema version is
   itself a 32-bit unsigned big-endian integer. Each part is length-framed so that no two different
   triples give the same bytes: without the lengths, a family `ab` with key `c…` and a family `a`
   with key `bc…` would authenticate each other's records. A record moved to another key, another
   family or another schema version fails authentication.
3. **Key labels.** On desktop, keys are derived with HKDF-SHA-256 from the device-bound key with the
   `info` values `firecraft/v1/family/<family id>/g<generation>`, `firecraft/v1/index` and
   `firecraft/v1/meta`. The family label of ADR-0005 gains the generation at its end. The generation
   is part of the label so that a family's key can be replaced by moving to the next generation,
   without touching the device-bound key and without disturbing any other family. The meta key seals
   the store's own records, the pointer records among them. On the web, each generation's key is
   generated inside WebCrypto as ADR-0005 says for family keys; the generation numbers and store keys
   are the same.
4. **Store keys.** A record's key is `<family id>/g<generation>/<keyed hash of the natural key>`, or
   `<family id>/g<generation>/<ordered suffix>` for a family read in order, where the suffix reveals
   nothing but order. The keyed hash is HMAC-SHA-256 under the index key (LOC-013). Generations
   start at 1.
5. **The pointer record.** `<family id>/current` names the live generation of its family and holds a
   count of the records sealed under that generation's key. The count is reserved in steps of
   65,536: before a seal that the count does not yet cover, the store raises it by 65,536 and writes
   it durably, and only then makes the seals it covers. A crash can therefore leave the count
   too high, never too low.
6. **The bound.** Before the count reaches 2^31, the family is rewritten into a new generation under
   that generation's key. By ADR-0005's analysis, the chance that two of *n* records sealed under one
   key share a random nonce is about n² / 2^97; at 2^31 records that is about 2^-35. The bound is
   half of ADR-0005's 2^32 and is a conservative choice: it leaves 2^31 seals of margin, so that a
   rewrite that cannot start at once (a crash, a full disk, the app closed while it runs) does not
   carry a key past the bound ADR-0005 sets.
7. **Migrations and rewrites** both use a new generation. The store writes every record of the
   family again under the new generation's key, with the new schema version for a migration and the
   same one for a rewrite, beside the old generation, and switches the pointer record last. An
   interrupted migration or rewrite leaves the old generation live and intact (ARC-024).
8. **What an older build does.** A build that meets an envelope version or a generation it does not
   know refuses that family, changes nothing in it, and says why. A store written by a newer version
   is refused as a whole, as LOC-023 says.

## Consequences

- One layout serves desktop and web, so the conformance suite of ADR-0006 can check the bytes of a
  record on both.
- Replacing a key is an ordinary rewrite: no change to the device-bound key, the keychain item or any
  other family.
- The count costs one extra durable write per 65,536 seals, not one per write.
- A family that is rewritten needs room for two generations for as long as the rewrite lasts.
- Changing any part of this layout is a change of the envelope version or of a schema version, and
  needs a migration (LOC-021).

## Alternatives considered

- **No envelope version byte.** Smaller by one byte. Rejected: a later layout could not be told from
  this one without trying to decrypt it.
- **Associated data joined with a separator.** Rejected: a separator can occur inside a store key, so
  two different triples could give the same bytes.
- **The key version kept in the record, not in the label.** Rejected: the key would still have to be
  found from somewhere, and the label is where derivation already takes its input.
- **A new device-bound key to replace a family key.** Rejected: it would replace every family's key
  and the keychain item at once.
- **A count raised with every seal.** Exact. Rejected: it needs a stored value updated in step with
  every write, which ADR-0005 rules out for the browser's store.
- **Counter nonces instead of random ones.** Rejected by ADR-0005 for the same reason.
- **Replace at ADR-0005's 2^32.** Rejected: it leaves no margin for a rewrite that cannot start at
  once.
